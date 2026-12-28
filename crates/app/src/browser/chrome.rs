//! Merge a user-selected Chrome profile without loading pages or accessing login data.
use rusqlite::{Connection, OpenFlags, params};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};
use url::Url;

#[derive(Clone, Copy, Deserialize)]
pub(super) struct Selection {
    history: bool,
    bookmarks: bool,
}

type Result<T> = std::result::Result<T, &'static str>;
pub(super) type Job = std::thread::JoinHandle<Result<String>>;

pub(super) fn start(profile: std::path::PathBuf, selection: Selection) -> Result<Job> {
    let dir = browser_engine::data_dir().ok_or("Import needs a normal Ply window.")?;
    std::thread::Builder::new()
        .name("chrome-import".into())
        .spawn(move || merge(&dir, &profile, selection))
        .map_err(|_| "Could not start import.")
}

fn web(raw: &str) -> Option<String> {
    if raw.len() > 8192 || raw.chars().any(char::is_control) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.into())
}

fn clean(text: &str) -> String {
    text.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(1024)
        .collect()
}

fn history(db: &Connection, path: &Path) -> rusqlite::Result<()> {
    let source = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    source.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")?;
    let mut query = source.prepare(
        "SELECT u.url, coalesce(u.title,''), v.visit_time
        FROM visits v JOIN urls u ON u.id=v.url WHERE v.visit_time>0",
    )?;
    let mut rows = query.query([])?;
    let mut insert = db.prepare("INSERT OR IGNORE INTO past VALUES(?,?,?)")?;
    while let Some(row) = rows.next()? {
        let Some(url) = web(&row.get::<_, String>(0)?) else {
            continue;
        };
        // Chrome counts microseconds from 1601. Ply stores whole Unix seconds.
        let seconds = row.get::<_, i64>(2)? / 1_000_000 - 11_644_473_600;
        if seconds >= 0 {
            insert.execute(params![url, clean(&row.get::<_, String>(1)?), seconds])?;
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct File {
    roots: BTreeMap<String, Node>,
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Node {
    Folder { name: String, children: Vec<Node> },
    Url { name: String, url: String },
}

fn stage(node: Node, folder: &str, insert: &mut rusqlite::Statement<'_>) -> rusqlite::Result<()> {
    match node {
        Node::Url { name, url } => {
            if let Some(url) = web(&url) {
                insert.execute(params![url, clean(&name), folder])?;
            }
        }
        Node::Folder { name, children } => {
            let name = clean(&name).replace(',', " ");
            let tag = if folder.is_empty() {
                name
            } else {
                format!("{folder} / {name}")
            };
            for child in children {
                stage(child, &tag, insert)?;
            }
        }
    }
    Ok(())
}

fn bookmarks(db: &Connection, path: &Path) -> Result<()> {
    const INVALID: &str = "Could not read Chrome Bookmarks. Choose a Chrome profile folder.";
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|_| INVALID)?;
    let mut bytes = Vec::new();
    file.take(32 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("Chrome Bookmarks exceeds 32 MB.");
    }
    let file: File = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    let mut insert = db
        .prepare("INSERT OR IGNORE INTO saved VALUES(?,?,?)")
        .map_err(|_| WRITE)?;
    for root in file.roots.into_values() {
        stage(root, "", &mut insert).map_err(|_| WRITE)?;
    }
    Ok(())
}

const WRITE: &str = "Could not update the Ply library. Close other Ply windows and retry.";

fn merge(dir: &Path, profile: &Path, selection: Selection) -> Result<String> {
    if !selection.history && !selection.bookmarks {
        return Err("Select history or bookmarks.");
    }
    let file = if selection.history {
        "history.sqlite3"
    } else {
        "bookmarks.sqlite3"
    };
    let mut db = Connection::open_with_flags(dir.join(file), OpenFlags::SQLITE_OPEN_READ_WRITE)
        .map_err(|_| WRITE)?;
    db.execute_batch(
        "CREATE TEMP TABLE past(url TEXT,title TEXT,stamp INTEGER, PRIMARY KEY(url,stamp));
        CREATE TEMP TABLE saved(url TEXT PRIMARY KEY,title TEXT,tags TEXT);",
    )
    .map_err(|_| WRITE)?;
    // Finish reading both sources before taking any lock on the live library.
    let staging = db.transaction().map_err(|_| WRITE)?;
    if selection.history {
        history(&staging, &profile.join("History"))
            .map_err(|_| "Could not read History. Quit Chrome and choose its profile folder.")?;
    }
    if selection.bookmarks {
        bookmarks(&staging, &profile.join("Bookmarks"))?;
    }
    staging.commit().map_err(|_| WRITE)?;
    if selection.bookmarks && selection.history {
        db.execute(
            "ATTACH ? AS library",
            [dir.join("bookmarks.sqlite3").to_str().ok_or(WRITE)?],
        )
        .map_err(|_| WRITE)?;
    }
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| WRITE)?;
    let mut result = Vec::new();
    if selection.history {
        tx.execute(
            "DELETE FROM past WHERE (url,stamp) IN (SELECT url,visited_at FROM visits)",
            [],
        )
        .map_err(|_| WRITE)?;
        let n = tx
            .execute(
                "INSERT INTO visits(url,title,visited_at)
             SELECT url,title,stamp FROM past ORDER BY stamp",
                [],
            )
            .map_err(|_| WRITE)?;
        result.push(format!("History visits added: {n}"));
    }
    if selection.bookmarks {
        let n = tx
            .execute(
                "INSERT INTO bookmarks(url,title,tags)
             SELECT url,title,tags FROM saved WHERE true ON CONFLICT(url) DO NOTHING",
                [],
            )
            .map_err(|_| WRITE)?;
        result.push(format!("Bookmarks added: {n}"));
    }
    tx.commit().map_err(|_| WRITE)?;
    Ok(result.join("  ·  "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "ply-import-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            fs::create_dir(&path).unwrap();
            let fixture = Self(path);
            fixture
                .open("history.sqlite3")
                .execute_batch("CREATE TABLE visits(url TEXT,title TEXT,visited_at INTEGER);")
                .unwrap();
            fixture
                .open("bookmarks.sqlite3")
                .execute_batch(
                    "CREATE TABLE bookmarks(url TEXT PRIMARY KEY,title TEXT,tags TEXT);
            INSERT INTO bookmarks VALUES('https://existing.example/','Mine','personal');",
                )
                .unwrap();
            fixture.open("History").execute_batch("CREATE TABLE urls(id INTEGER PRIMARY KEY,url TEXT,title TEXT);
            CREATE TABLE visits(url INTEGER,visit_time INTEGER);
            INSERT INTO urls VALUES(1,'https://example.org','Site'),(2,'chrome://settings','Settings'),(3,'https://user:pass@example.org','Private');
            INSERT INTO visits VALUES(1,11644473700000000),(1,11644473800000000),(2,11644473800000000),(3,11644473800000000);").unwrap();
            fs::write(fixture.0.join("Bookmarks"),r#"{"roots":{"bookmark_bar":{"type":"folder","name":"Toolbar","children":[
            {"type":"folder","name":"Work","children":[{"type":"url","name":"Docs","url":"https://docs.example/"}]},
            {"type":"url","name":"Another","url":"https://existing.example/"},
            {"type":"url","name":"Unsafe","url":"javascript:alert(1)"}]}}}"#).unwrap();
            fixture
        }
        fn open(&self, file: &str) -> Connection {
            Connection::open(self.0.join(file)).unwrap()
        }
        fn import(&self, history: bool, bookmarks: bool) -> Result<String> {
            merge(&self.0, &self.0, Selection { history, bookmarks })
        }
    }
    #[test]
    fn merge_twice_preserves_existing_data_and_source() {
        let f = Fixture::new();
        let original = fs::read(f.0.join("History")).unwrap();
        assert_eq!(
            f.import(true, true).unwrap(),
            "History visits added: 2  ·  Bookmarks added: 1"
        );
        assert_eq!(
            f.import(true, true).unwrap(),
            "History visits added: 0  ·  Bookmarks added: 0"
        );
        assert_eq!(fs::read(f.0.join("History")).unwrap(), original);
        let db = f.open("history.sqlite3");
        assert_eq!(
            db.query_row(
                "SELECT min(visited_at),max(visited_at) FROM visits",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            )
            .unwrap(),
            (100, 200)
        );
        let db = f.open("bookmarks.sqlite3");
        for (title, tags) in [("Docs", "Toolbar / Work"), ("Mine", "personal")] {
            assert_eq!(
                db.query_row("SELECT tags FROM bookmarks WHERE title=?", [title], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap(),
                tags
            );
        }
    }

    #[test]
    fn destination_failure_rolls_back_both_libraries() {
        let f = Fixture::new();
        f.open("bookmarks.sqlite3").execute_batch(
            "CREATE TRIGGER reject BEFORE INSERT ON bookmarks BEGIN SELECT RAISE(ABORT,'full'); END;"
        ).unwrap();
        assert_eq!(f.import(true, true), Err(WRITE));
        assert_eq!(f.import(true, false).unwrap(), "History visits added: 2");
    }

    #[test]
    fn broken_source_does_not_partially_merge() {
        let f = Fixture::new();
        fs::write(f.0.join("Bookmarks"), "{").unwrap();
        assert!(f.import(true, true).is_err());
        assert_eq!(f.import(true, false).unwrap(), "History visits added: 2");
        assert!(f.import(false, false).is_err());
    }
    #[test]
    fn bookmarks_only_does_not_require_history() {
        let f = Fixture::new();
        fs::remove_file(f.0.join("History")).unwrap();
        assert_eq!(f.import(false, true).unwrap(), "Bookmarks added: 1");
    }
}
