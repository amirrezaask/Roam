use rusqlite::{Connection, OpenFlags, params};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) struct Bookmarks {
    db: Option<Connection>,
    location: Option<PathBuf>,
    pub pending: Option<(String, String)>,
    revision: std::cell::Cell<u64>,
}
impl Bookmarks {
    pub fn new() -> Self {
        static MEMORY_ID: AtomicU64 = AtomicU64::new(0);
        let location = if cfg!(test) || browser_engine::private_window() {
            Some(PathBuf::from(format!(
                "file:ply-bookmarks-{}-{}?mode=memory&cache=shared",
                std::process::id(),
                MEMORY_ID.fetch_add(1, Ordering::Relaxed)
            )))
        } else {
            browser_engine::data_dir().and_then(|dir| {
                std::fs::create_dir_all(&dir).ok()?;
                Some(dir.join("bookmarks.sqlite3"))
            })
        };
        let db = location.as_ref().and_then(|path| {
            Connection::open_with_flags(path, OpenFlags::default() | OpenFlags::SQLITE_OPEN_URI)
                .ok()
        });
        let schema = "CREATE TABLE IF NOT EXISTS bookmarks(
            url TEXT PRIMARY KEY NOT NULL,
            title TEXT NOT NULL,
            tags TEXT NOT NULL
        )";
        Self {
            db: db.filter(|db| db.execute_batch(schema).is_ok()),
            location,
            pending: None,
            revision: std::cell::Cell::new(0),
        }
    }
    pub(super) fn connection(&self) -> rusqlite::Result<&Connection> {
        self.db.as_ref().ok_or(rusqlite::Error::InvalidQuery)
    }
    pub(super) fn revision(&self) -> u64 {
        self.revision.get()
    }
    pub(super) fn changed(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
    }
    pub fn tags(&self, url: &str) -> rusqlite::Result<Option<String>> {
        use rusqlite::OptionalExtension;
        self.connection()?
            .query_row("SELECT tags FROM bookmarks WHERE url=?", [url], |r| {
                r.get(0)
            })
            .optional()
    }
    pub fn save(&mut self, raw: &str) -> rusqlite::Result<()> {
        let Some((url, title)) = &self.pending else {
            return Err(rusqlite::Error::InvalidQuery);
        };
        let mut tags = raw
            .split(',')
            .map(|s| s.trim().trim_start_matches('#').to_lowercase())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        tags.sort();
        tags.dedup();
        self.connection()?.execute(
            "INSERT OR REPLACE INTO bookmarks(url,title,tags) VALUES (?,?,?)",
            params![url, title, tags.join(", ")],
        )?;
        self.changed();
        self.pending = None;
        Ok(())
    }
    pub fn remove(&self, url: &str) -> rusqlite::Result<bool> {
        let removed = self
            .connection()?
            .execute("DELETE FROM bookmarks WHERE url=?", [url])?
            > 0;
        if removed {
            self.changed();
        }
        Ok(removed)
    }
    pub(super) fn location(&self) -> Option<PathBuf> {
        self.db.as_ref()?;
        self.location.clone()
    }
    #[cfg(test)]
    pub fn search(&self, query: &str) -> rusqlite::Result<Vec<(String, String)>> {
        BookmarkIndex::default().search(self.connection()?, query, || false)
    }
}

struct Bookmark {
    title: String,
    url: String,
    tags: String,
    lower_title: String,
    lower_url: String,
    lower_tags: String,
}

#[derive(Default)]
pub(super) struct BookmarkIndex {
    version: Option<i64>,
    entries: Vec<Bookmark>,
}

impl BookmarkIndex {
    pub(super) fn search(
        &mut self,
        db: &Connection,
        query: &str,
        cancelled: impl Fn() -> bool,
    ) -> rusqlite::Result<Vec<(String, String)>> {
        let version = db.query_row("PRAGMA data_version", [], |row| row.get(0))?;
        if self.version != Some(version) {
            self.version = None;
            let mut entries = Vec::new();
            let mut stmt =
                db.prepare("SELECT title,url,tags FROM bookmarks ORDER BY rowid DESC")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                if cancelled() {
                    return Ok(Vec::new());
                }
                let title: String = row.get(0)?;
                let url: String = row.get(1)?;
                let tags: String = row.get(2)?;
                entries.push(Bookmark {
                    lower_title: title.to_lowercase(),
                    lower_url: url.to_lowercase(),
                    lower_tags: tags.to_lowercase(),
                    title,
                    url,
                    tags,
                });
            }
            self.entries = entries;
            self.version = Some(version);
        }
        let query = query.to_lowercase();
        let pattern = Pattern::new(&query);
        let mut results = Vec::new();
        for entry in &self.entries {
            if cancelled() {
                return Ok(Vec::new());
            }
            let label = || {
                if entry.tags.is_empty() {
                    format!("{}   ·   {}", entry.title, entry.url)
                } else {
                    format!("{}   ·   {}   ·   {}", entry.title, entry.tags, entry.url)
                }
            };
            let matches = entry.lower_title.contains(&query)
                || entry.lower_url.contains(&query)
                || (!entry.tags.is_empty() && entry.lower_tags.contains(&query))
                || (query.contains([' ', '·']) && {
                    if entry.tags.is_empty() {
                        pattern.matches(&[&entry.lower_title, "   ·   ", &entry.lower_url])
                    } else {
                        pattern.matches(&[
                            &entry.lower_title,
                            "   ·   ",
                            &entry.lower_tags,
                            "   ·   ",
                            &entry.lower_url,
                        ])
                    }
                });
            if matches {
                results.push((label(), entry.url.clone()));
                if results.len() == 7 {
                    break;
                }
            }
        }
        Ok(results)
    }
}
// Match across field separators without constructing a label for each candidate.
struct Pattern<'a> {
    bytes: &'a [u8],
    fallback: Vec<usize>,
}

impl<'a> Pattern<'a> {
    fn new(query: &'a str) -> Self {
        let bytes = query.as_bytes();
        let mut fallback = vec![0; bytes.len()];
        let mut matched = 0;
        for i in 1..bytes.len() {
            while matched > 0 && bytes[i] != bytes[matched] {
                matched = fallback[matched - 1];
            }
            if bytes[i] == bytes[matched] {
                matched += 1;
            }
            fallback[i] = matched;
        }
        Self { bytes, fallback }
    }

    fn matches(&self, parts: &[&str]) -> bool {
        if self.bytes.is_empty() {
            return true;
        }
        let mut matched = 0;
        for byte in parts.iter().flat_map(|part| part.bytes()) {
            while matched > 0 && byte != self.bytes[matched] {
                matched = self.fallback[matched - 1];
            }
            if byte == self.bytes[matched] {
                matched += 1;
                if matched == self.bytes.len() {
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_preserves_unicode_order_and_separators() {
        let mut db = Bookmarks::new();
        for (url, title, tags) in [
            ("https://first.test/", "École", "Rust"),
            ("https://second.test/", "ÉCOLE deux", "Design"),
        ] {
            db.pending = Some((url.into(), title.into()));
            db.save(tags).unwrap();
        }
        let rows = db.search("école").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].1, "https://second.test/");
        assert_eq!(db.search("e   ·   rust").unwrap().len(), 1);
    }

    #[test]
    fn update_search_and_remove() {
        let mut db = Bookmarks::new();
        for tags in ["Old", "Rust, #design, RUST"] {
            db.pending = Some(("https://example.test/".into(), "Example".into()));
            db.save(tags).unwrap();
        }
        assert!(db.search("old").unwrap().is_empty());
        assert_eq!(db.search("DESIGN").unwrap().len(), 1);
        assert_eq!(
            db.tags("https://example.test/").unwrap().as_deref(),
            Some("design, rust")
        );
        assert!(db.remove("https://example.test/").unwrap());
        assert!(db.search("").unwrap().is_empty());
    }
}
