//! Local address suggestions. SQLite reads and matching stay off the AppKit thread.
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};

#[derive(Default)]
pub(super) struct Completion {
    worker: Option<(Sender<String>, Receiver<String>)>,
}

impl Completion {
    pub(super) fn request(&mut self, path: &Path, query: &str) {
        if query.is_empty() {
            return;
        }
        if let Some((send, _)) = &self.worker
            && send.send(query.to_owned()).is_ok()
        {
            return;
        }
        let path = path.to_owned();
        let (send, requests) = mpsc::channel::<String>();
        let (results, receive) = mpsc::channel();
        let _ = send.send(query.to_owned());
        if std::thread::Builder::new()
            .name("history-search".into())
            .spawn(move || {
                let Ok(db) = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                else {
                    return;
                };
                let mut index = Index::default();
                // Release large history indexes between bursts without racing
                // a new request against worker shutdown.
                loop {
                    let mut text = match requests.recv_timeout(std::time::Duration::from_secs(300))
                    {
                        Ok(text) => text,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            index = Index::default();
                            continue;
                        }
                    };
                    if index.refresh(&db).is_err() {
                        continue;
                    }
                    // Loading a large import may span several keystrokes.
                    for newer in requests.try_iter() {
                        text = newer;
                    }
                    if results.send(index.suggest(&text)).is_err() {
                        break;
                    }
                }
            })
            .is_ok()
        {
            self.worker = Some((send, receive));
        }
    }

    pub(super) fn ready(&self) -> Option<String> {
        self.worker.as_ref()?.1.try_iter().last()
    }
}

struct Page {
    title: String,
    host: String,
    text: String,
    latest: i64,
    count: u32,
}

#[derive(Default)]
struct Index {
    version: Option<i64>,
    cursor: i64,
    pages: HashMap<String, Page>,
    #[cfg(test)]
    rows_read: usize,
    #[cfg(test)]
    rebuilds: usize,
}

fn bare(url: &str) -> &str {
    let site = url.split_once("://").map_or(url, |(_, site)| site);
    site.strip_prefix("www.").unwrap_or(site)
}

fn is_web(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

fn make_page(url: &str, title: &str, latest: i64, count: i64) -> Page {
    let title = title.replace(['\n', '\r', '\t'], " ");
    let site = bare(url);
    let host = site
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let text = format!("{site} {title}").to_lowercase();
    Page {
        title,
        host,
        text,
        latest,
        count: u32::try_from(count).unwrap_or(u32::MAX),
    }
}

impl Index {
    fn refresh(&mut self, db: &Connection) -> rusqlite::Result<()> {
        let version = db.query_row("PRAGMA data_version", [], |row| row.get(0))?;
        if self.version == Some(version) {
            return Ok(());
        }
        // Read the journal and the visit rows from the same SQLite snapshot.
        let tx = db.unchecked_transaction()?;
        let (first, last): (Option<i64>, Option<i64>) = tx.query_row(
            "SELECT (SELECT min(seq) FROM visit_changes),(SELECT max(seq) FROM visit_changes)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let cursor = last.unwrap_or(0);
        let incremental = self.version.is_some()
            && cursor > self.cursor
            && first.is_some_and(|first| first <= self.cursor.saturating_add(1))
            && !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM visit_changes WHERE seq > ?1 AND visit_id IS NULL)",
                [self.cursor],
                |row| row.get::<_, bool>(0),
            )?;
        if incremental {
            let mut changes = Vec::new();
            {
                let mut urls =
                    tx.prepare("SELECT DISTINCT url FROM visit_changes JOIN visits ON visits.id = visit_id WHERE seq > ?1")?;
                let mut summary = tx.prepare(
                    "SELECT title,visited_at,(SELECT count(*) FROM visits WHERE url = ?1)
                     FROM visits WHERE url = ?1 ORDER BY visited_at DESC,id DESC LIMIT 1",
                )?;
                let mut rows = urls.query([self.cursor])?;
                while let Some(row) = rows.next()? {
                    let url: String = row.get(0)?;
                    let page = if is_web(&url) {
                        summary
                            .query_row([&url], |row| {
                                Ok(make_page(
                                    &url,
                                    &row.get::<_, String>(0)?,
                                    row.get(1)?,
                                    row.get::<_, i64>(2)?,
                                ))
                            })
                            .optional()?
                    } else {
                        None
                    };
                    changes.push((url, page));
                }
            }
            tx.commit()?;
            #[cfg(test)]
            {
                self.rows_read += changes.len();
            }
            for (url, page) in changes {
                if let Some(page) = page {
                    self.pages.insert(url, page);
                } else {
                    self.pages.remove(&url);
                }
            }
        } else {
            // A missing journal segment or an untracked database change needs a full refresh.
            let mut pages: HashMap<String, Page> = HashMap::new();
            #[cfg(test)]
            let mut rows_read = 0;
            {
                let mut stmt = tx.prepare(
                    "SELECT url,title,visited_at FROM visits ORDER BY visited_at DESC,id DESC",
                )?;
                let mut rows = stmt.query([])?;
                while let Some(row) = rows.next()? {
                    #[cfg(test)]
                    {
                        rows_read += 1;
                    }
                    let url: String = row.get(0)?;
                    if let Some(page) = pages.get_mut(&url) {
                        page.count = page.count.saturating_add(1);
                    } else if is_web(&url) {
                        let page = make_page(&url, &row.get::<_, String>(1)?, row.get(2)?, 1);
                        pages.insert(url, page);
                    }
                }
            }
            tx.commit()?;
            self.pages = pages;
            #[cfg(test)]
            {
                self.rows_read += rows_read;
                self.rebuilds += 1;
            }
        }
        self.cursor = cursor;
        self.version = Some(version);
        Ok(())
    }

    fn suggest(&self, raw: &str) -> String {
        let lower = raw.trim().to_lowercase();
        let query = bare(&lower);
        let tokens: Vec<_> = query.split_whitespace().collect();
        let mut best = Vec::with_capacity(7);
        if !tokens.is_empty() {
            for (url, page) in &self.pages {
                let Some(score) = score(page, query, &tokens) else {
                    continue;
                };
                let item = (score, page.count.ilog2().min(8), page.latest, url);
                let pos = best.partition_point(|entry| *entry > item);
                if pos < 6 {
                    best.insert(pos, item);
                    best.truncate(6);
                }
            }
        }
        let mut rows = Vec::with_capacity(6);
        let mut inline = None;
        for (_, _, _, url) in best {
            let page = &self.pages[url];
            // Only complete a plain hostname prefix. Never append a private path,
            // query string or a different scheme to a typed address.
            if rows.is_empty()
                && raw.len() >= 2
                && lower != "localhost"
                && raw.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                && page.host.starts_with(&lower)
                && page.host.len() > lower.len()
                && !page.host.contains(['@', ':'])
                && page.host.contains('.')
                && let Ok(parsed) = url::Url::parse(url)
                && parsed.username().is_empty()
                && parsed.password().is_none()
            {
                let origin = format!("{}/", parsed.origin().ascii_serialization());
                inline = Some(page.host.as_str());
                rows.push(("Open site", origin));
            }
            if !rows.iter().any(|(_, link)| link == url) && rows.len() < 6 {
                rows.push((page.title.as_str(), url.clone()));
            }
        }
        serde_json::json!({"query":raw,"inline":inline,"rows":rows}).to_string()
    }
}

fn score(page: &Page, query: &str, tokens: &[&str]) -> Option<usize> {
    if page.host == query {
        return Some(1000);
    }
    if page.host.starts_with(query) {
        return Some(900);
    }
    if page.host.contains(query) {
        return Some(800);
    }
    if page.text.contains(query) {
        return Some(700);
    }
    let mut quality = 600;
    for token in tokens {
        if page.text.contains(token) {
            continue;
        }
        if token.chars().count() < 3 {
            return None;
        }
        let mut rest = page.text.as_str();
        let mut gaps = 0;
        for (i, c) in token.chars().enumerate() {
            let offset = rest.find(c)?;
            if i > 0 {
                gaps += offset;
            }
            if gaps > token.len() * 3 {
                return None;
            }
            rest = &rest[offset + c.len_utf8()..];
        }
        quality = quality.min(500usize.saturating_sub(gaps));
    }
    Some(quality)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn fixture() -> Index {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE visits(id INTEGER PRIMARY KEY,url TEXT,title TEXT,visited_at INTEGER);
         INSERT INTO visits(url,title,visited_at) VALUES
          ('https://github.com/rust-lang/rust','Old title',5),
          ('https://github.com/rust-lang/rust','Rust repository',6),
          ('https://example.org/news','GitHub news',10),
          ('https://gitlab.com/team','Other project',9),
          ('https://docs.example.org/guide','Résumé Guide',7);",
        )
        .unwrap();
        super::super::session::initialize_history(&db).unwrap();
        let mut index = Index::default();
        index.refresh(&db).unwrap();
        index
    }

    fn result(index: &Index, query: &str) -> Value {
        serde_json::from_str(&index.suggest(query)).unwrap()
    }

    #[test]
    fn frequent_host_completes_only_its_origin() {
        let index = fixture();
        let hits = result(&index, "GiT");
        assert_eq!(hits["inline"], "github.com");
        assert_eq!(hits["rows"][0][1], "https://github.com/");
        assert_eq!(hits["rows"][1][0], "Rust repository");
        assert_eq!(hits["rows"].as_array().unwrap().len(), 4);
        for raw in [
            "g",
            "git ",
            "github.com",
            "https://git",
            "gitlab.com/team",
            "rust repo",
        ] {
            assert!(result(&index, raw)["inline"].is_null());
        }
    }

    #[test]
    fn fuzzy_titles_hosts_and_multiple_terms() {
        let index = fixture();
        for raw in ["gthb", "repo rst", "RUST github", "rstlng"] {
            assert_eq!(
                result(&index, raw)["rows"][0][1],
                "https://github.com/rust-lang/rust"
            );
        }
        assert_eq!(result(&index, "RÉSUMÉ")["rows"][0][0], "Résumé Guide");
        assert_eq!(
            result(&index, "not-in-my-library")["rows"],
            serde_json::json!([])
        );
    }
    #[test]
    fn background_index_sees_visits_added_after_open() {
        let path = std::env::temp_dir().join(format!(
            "roam-history-{}-{:?}.sqlite3",
            std::process::id(),
            std::thread::current().id()
        ));
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE visits(id INTEGER PRIMARY KEY,url TEXT,title TEXT,visited_at INTEGER);",
        )
        .unwrap();
        super::super::session::initialize_history(&db).unwrap();
        let mut service = Completion::default();
        service.request(&path, "");
        assert!(service.worker.is_none());
        let mut query = || {
            service.request(&path, "gthb");
            let reply = service
                .worker
                .as_ref()
                .unwrap()
                .1
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap();
            serde_json::from_str::<Value>(&reply).unwrap()
        };
        assert_eq!(query()["rows"], serde_json::json!([]));
        db.execute_batch(
            "INSERT INTO visits(url,title,visited_at) VALUES('https://github.com/','GitHub',1)",
        )
        .unwrap();
        assert_eq!(query()["rows"][0][1], "https://github.com/");
        drop(service);
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn refresh_reads_only_changed_urls_and_preserves_latest_and_frequency() {
        let path = std::env::temp_dir().join(format!(
            "roam-history-journal-{}-{:?}.sqlite3",
            std::process::id(),
            std::thread::current().id()
        ));
        let writer = Connection::open(&path).unwrap();
        super::super::session::initialize_history(&writer).unwrap();
        writer
            .execute_batch(
                "WITH RECURSIVE n(i) AS (
                VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<1000
            ) INSERT INTO visits(url,title,visited_at)
              SELECT 'https://example.org/' || i,'Original',i FROM n;
             INSERT INTO visits(url,title,visited_at)
             VALUES ('https://example.org/1','Latest',2000);",
            )
            .unwrap();
        let reader = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let mut index = Index::default();
        index.refresh(&reader).unwrap();
        assert_eq!(index.rows_read, 1001);
        assert_eq!(index.rebuilds, 1);
        let url = "https://example.org/1";
        assert_eq!(index.pages[url].count, 2);
        assert_eq!(index.pages[url].title, "Latest");

        writer
            .execute(
                "UPDATE visits SET title='Edited' WHERE url=?1 AND visited_at=2000",
                [url],
            )
            .unwrap();
        index.refresh(&reader).unwrap();
        assert_eq!(index.rows_read, 1002);
        assert_eq!(index.rebuilds, 1);
        assert_eq!(index.pages[url].title, "Edited");
        assert_eq!(index.pages[url].latest, 2000);

        // Imports and edits from another window use the same journal.
        writer.execute_batch(
            "DELETE FROM visits WHERE visited_at=2000;
             UPDATE visits SET url='https://other.example/' WHERE url='https://example.org/2';
             INSERT INTO visits(url,title,visited_at) VALUES ('https://import.example/','Import',3000);",
        ).unwrap();
        index.refresh(&reader).unwrap();
        // The journal never stores the old destination, so deletes and URL
        // rewrites invalidate the full index.
        assert_eq!(index.rebuilds, 2);
        assert_eq!(index.pages[url].count, 1);
        assert_eq!(index.pages[url].title, "Original");
        assert!(!index.pages.contains_key("https://example.org/2"));
        assert!(index.pages.contains_key("https://other.example/"));
        assert!(index.pages.contains_key("https://import.example/"));
        drop(reader);
        drop(writer);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_missed_journal_segment_rebuilds_the_index() {
        let path = std::env::temp_dir().join(format!(
            "roam-history-gap-{}-{:?}.sqlite3",
            std::process::id(),
            std::thread::current().id()
        ));
        let writer = Connection::open(&path).unwrap();
        super::super::session::initialize_history(&writer).unwrap();
        let reader = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let mut index = Index::default();
        index.refresh(&reader).unwrap();
        writer
            .execute_batch(
                "WITH RECURSIVE n(i) AS (
                VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<4100
            ) INSERT INTO visits(url,title,visited_at)
              SELECT 'https://example.org/' || i,'Page',i FROM n;",
            )
            .unwrap();
        index.refresh(&reader).unwrap();
        assert_eq!(index.rebuilds, 2);
        assert_eq!(index.pages.len(), 4100);
        drop(reader);
        drop(writer);
        std::fs::remove_file(path).unwrap();
    }
}
