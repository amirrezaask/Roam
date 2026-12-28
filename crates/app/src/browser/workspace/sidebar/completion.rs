//! Local address suggestions. SQLite reads and matching stay off the AppKit thread.
use rusqlite::{Connection, OpenFlags};
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

#[derive(Default)]
pub(super) struct Completion {
    worker: Option<(Sender<String>, Receiver<String>)>,
}

impl Completion {
    pub(super) fn request(&mut self, path: &Path, query: &str) {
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
                while let Ok(mut text) = requests.recv_timeout(Duration::from_secs(60)) {
                    if index.refresh(&db).is_err() {
                        continue;
                    }
                    // Loading a large import may span several keystrokes.
                    for newer in requests.try_iter() {
                        text = newer;
                    }
                    if !text.is_empty() && results.send(index.suggest(&text)).is_err() {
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
    pages: HashMap<String, Page>,
}

fn bare(url: &str) -> &str {
    let site = url.split_once("://").map_or(url, |(_, site)| site);
    site.strip_prefix("www.").unwrap_or(site)
}

impl Index {
    fn refresh(&mut self, db: &Connection) -> rusqlite::Result<()> {
        let version = db.query_row("PRAGMA data_version", [], |row| row.get(0))?;
        if self.version == Some(version) {
            return Ok(());
        }
        self.version = None;
        self.pages.clear();
        let mut stmt =
            db.prepare("SELECT url,title,visited_at FROM visits ORDER BY visited_at DESC,id DESC")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let url: String = row.get(0)?;
            if let Some(page) = self.pages.get_mut(&url) {
                page.count += 1;
                continue;
            }
            if !url.starts_with("https://") && !url.starts_with("http://") {
                continue;
            }
            let title: String = row.get(1)?;
            let title = title.replace(['\n', '\r', '\t'], " ");
            let site = bare(&url);
            let host = site
                .split(['/', '?', '#'])
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let text = format!("{site} {title}").to_lowercase();
            self.pages.insert(
                url,
                Page {
                    title,
                    host,
                    text,
                    latest: row.get(2)?,
                    count: 1,
                },
            );
        }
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
            "ply-history-{}-{:?}.sqlite3",
            std::process::id(),
            std::thread::current().id()
        ));
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE visits(id INTEGER PRIMARY KEY,url TEXT,title TEXT,visited_at INTEGER);",
        )
        .unwrap();
        let mut service = Completion::default();
        let mut query = || {
            service.request(&path, "gthb");
            let reply = service
                .worker
                .as_ref()
                .unwrap()
                .1
                .recv_timeout(Duration::from_secs(3))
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
}
