use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

mod native;
use super::super::{Tx, Window};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Record {
    title: String,
    url: String,
    tags: String,
}

fn normalize_tags(raw: &str) -> String {
    let mut tags = raw
        .split(',')
        .map(|s| s.trim().trim_start_matches('#').to_lowercase())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    tags.sort();
    tags.dedup();
    tags.join(", ")
}

fn records(db: &Connection) -> rusqlite::Result<Vec<Record>> {
    let mut statement = db.prepare("SELECT title,url,tags FROM bookmarks ORDER BY rowid DESC")?;
    let rows = statement.query_map([], |row| {
        Ok(Record {
            title: row.get(0)?,
            url: row.get(1)?,
            tags: row.get(2)?,
        })
    })?;
    rows.collect()
}

fn store(db: &mut Connection, original: Option<&str>, record: &Record) -> rusqlite::Result<()> {
    let transaction = db.transaction()?;
    match original {
        Some(url) if url == record.url => {
            let count = transaction.execute(
                "UPDATE bookmarks SET title=?,tags=? WHERE url=?",
                params![record.title, record.tags, url],
            )?;
            if count == 0 {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
        }
        Some(url) => {
            let count = transaction.execute(
                "UPDATE bookmarks SET url=?,title=?,tags=? WHERE url=?",
                params![record.url, record.title, record.tags, url],
            )?;
            if count == 0 {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
        }
        None => {
            transaction.execute(
                "INSERT INTO bookmarks(url,title,tags) VALUES (?,?,?)",
                params![record.url, record.title, record.tags],
            )?;
        }
    }
    transaction.commit()
}

impl Window {
    pub(in crate::browser) fn edit_bookmarks(&mut self, _tx: &mut Tx) {
        if !self
            .ws
            .bookmarks
            .location()
            .is_some_and(|path| native::organize(&path))
        {
            self.engine.address_error("Bookmarks unavailable");
        }
    }

    pub(in crate::browser) fn poll_bookmark_actions(&mut self, tx: &mut Tx) -> bool {
        let changed = native::take_changed();
        if changed {
            self.ws.bookmarks.changed();
        }
        let Some(url) = native::take_open() else {
            return changed;
        };
        if let Ok(url) = super::super::destination(&url) {
            self.create_tab(&url, None, String::new(), tx);
            true
        } else {
            changed
        }
    }

    pub(in crate::browser::workspace) fn bookmark_page(&mut self) -> bool {
        let url = self.nav.url.clone();
        let record = self.ws.bookmarks.connection().and_then(|db| {
            db.query_row(
                "SELECT title,url,tags FROM bookmarks WHERE url=?",
                [&url],
                |row| {
                    Ok(Record {
                        title: row.get(0)?,
                        url: row.get(1)?,
                        tags: row.get(2)?,
                    })
                },
            )
            .optional()
        });
        let Ok(existing) = record else { return false };
        let original = existing.as_ref().map(|record| record.url.clone());
        let record = existing.unwrap_or_else(|| Record {
            title: if self.nav.title.is_empty() {
                url.clone()
            } else {
                self.nav.title.clone()
            },
            url,
            tags: String::new(),
        });
        self.ws
            .bookmarks
            .location()
            .is_some_and(|path| native::edit(&path, &record, original))
    }
}

pub(super) struct Bookmarks {
    db: Option<Connection>,
    location: Option<PathBuf>,
    revision: std::cell::Cell<u64>,
}
impl Bookmarks {
    pub fn new() -> Self {
        static MEMORY_ID: AtomicU64 = AtomicU64::new(0);
        let location = if cfg!(test) || browser_engine::private_window() {
            Some(PathBuf::from(format!(
                "file:roam-bookmarks-{}-{}?mode=memory&cache=shared",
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
    #[cfg(test)]
    pub(super) fn test_save(&mut self, url: &str, title: &str, tags: &str) {
        let db = self.db.as_mut().unwrap();
        let exists = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM bookmarks WHERE url=?)",
                [url],
                |r| r.get::<_, bool>(0),
            )
            .unwrap();
        store(
            db,
            exists.then_some(url),
            &Record {
                title: title.into(),
                url: url.into(),
                tags: normalize_tags(tags),
            },
        )
        .unwrap();
        self.changed();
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
    searchable: String,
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
                    searchable: label(&title, &tags, &url).to_lowercase(),
                    title,
                    url,
                    tags,
                });
            }
            self.entries = entries;
            self.version = Some(version);
        }
        let query = query.to_lowercase();
        let mut results = Vec::new();
        for entry in &self.entries {
            if cancelled() {
                return Ok(Vec::new());
            }
            if entry.searchable.contains(&query) {
                results.push((
                    label(&entry.title, &entry.tags, &entry.url),
                    entry.url.clone(),
                ));
                if results.len() == 7 {
                    break;
                }
            }
        }
        Ok(results)
    }
}
fn label(title: &str, tags: &str, url: &str) -> String {
    if tags.is_empty() {
        format!("{title}   ·   {url}")
    } else {
        format!("{title}   ·   {tags}   ·   {url}")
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
            db.test_save(url, title, tags);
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
            db.test_save("https://example.test/", "Example", tags);
        }
        assert!(db.search("old").unwrap().is_empty());
        assert_eq!(db.search("DESIGN").unwrap().len(), 1);
        assert_eq!(
            records(db.connection().unwrap()).unwrap()[0].tags,
            "design, rust"
        );
        assert!(db.remove("https://example.test/").unwrap());
        assert!(db.search("").unwrap().is_empty());
    }

    #[test]
    fn changing_url_cannot_replace_another_bookmark() {
        let mut bookmarks = Bookmarks::new();
        bookmarks.test_save("https://one.test/", "One", "first");
        bookmarks.test_save("https://two.test/", "Two", "second");
        let db = bookmarks.db.as_mut().unwrap();
        let replacement = Record {
            url: "https://two.test/".into(),
            title: "Changed".into(),
            tags: String::new(),
        };
        assert!(store(db, Some("https://one.test/"), &replacement).is_err());
        assert_eq!(records(db).unwrap().len(), 2);
        assert!(records(db).unwrap().iter().any(|r| r.title == "One"));
        assert!(records(db).unwrap().iter().any(|r| r.title == "Two"));
    }
}
