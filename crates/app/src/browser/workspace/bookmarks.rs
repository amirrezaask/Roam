use rusqlite::{Connection, params};

pub(super) struct Bookmarks {
    db: Option<Connection>,
    pub pending: Option<(String, String)>,
    revision: std::cell::Cell<u64>,
}
impl Bookmarks {
    pub fn new() -> Self {
        let db = if cfg!(test) || browser_engine::private_window() {
            Connection::open_in_memory().ok()
        } else {
            browser_engine::data_dir().and_then(|dir| {
                std::fs::create_dir_all(&dir).ok()?;
                Connection::open(dir.join("bookmarks.sqlite3")).ok()
            })
        };
        let schema = "CREATE TABLE IF NOT EXISTS bookmarks(
            url TEXT PRIMARY KEY NOT NULL,
            title TEXT NOT NULL,
            tags TEXT NOT NULL
        )";
        Self {
            db: db.filter(|db| db.execute_batch(schema).is_ok()),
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
    pub fn search(&self, query: &str) -> rusqlite::Result<Vec<(String, String)>> {
        let mut stmt = self
            .connection()?
            .prepare("SELECT title,url,tags FROM bookmarks ORDER BY rowid DESC")?;
        let mut rows = stmt.query([])?;
        let mut result = Vec::new();
        let q = query.to_lowercase();
        while let Some(row) = rows.next()? {
            let title: String = row.get(0)?;
            let url: String = row.get(1)?;
            let tags: String = row.get(2)?;
            let label = if tags.is_empty() {
                format!("{title}   ·   {url}")
            } else {
                format!("{title}   ·   {tags}   ·   {url}")
            };
            if label.to_lowercase().contains(&q) {
                result.push((label, url));
                if result.len() == 7 {
                    break;
                }
            }
        }
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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
