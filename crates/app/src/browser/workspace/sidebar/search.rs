//! Cancellable library searches and the choices currently shown in the palette.
use super::palette::Choice;
use crate::browser::workspace::bookmarks::BookmarkIndex;
use rusqlite::{Connection, OpenFlags};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

#[derive(Clone, PartialEq)]
pub(super) enum Source {
    History(PathBuf),
    Bookmarks(PathBuf),
}

struct Request {
    generation: u64,
    source: Source,
    query: String,
}

type SearchResponse = (u64, Option<Vec<(String, String)>>);
struct Worker {
    requests: mpsc::Sender<Request>,
    results: mpsc::Receiver<SearchResponse>,
}

#[derive(Default)]
pub(super) struct Search {
    generation: Arc<AtomicU64>,
    worker: Option<Worker>,
    query: String,
    displayed: Vec<(String, Choice)>,
}

impl Search {
    pub(super) fn begin(&mut self, query: &str) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        query.trim().clone_into(&mut self.query);
        self.displayed.clear();
    }

    pub(super) fn display(&mut self, choices: Vec<(String, Choice)>) -> String {
        self.displayed = choices.into_iter().take(7).collect();
        self.displayed
            .iter()
            .map(|(label, _)| label.replace(['\r', '\n'], " "))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(super) fn is_current(&self, value: &str) -> bool {
        value.trim() == self.query
    }

    pub(super) fn take(&mut self, query: &str, selected: usize) -> Option<Choice> {
        if self.query != query.trim() || selected >= self.displayed.len() {
            return None;
        }
        Some(self.displayed.swap_remove(selected).1)
    }

    pub(super) fn request(&mut self, source: Source, query: &str) -> bool {
        if self.worker.is_none() {
            let (requests, receive) = mpsc::channel::<Request>();
            let (send, results) = mpsc::channel();
            let generation = self.generation.clone();
            if std::thread::Builder::new()
                .name("palette-search".into())
                .spawn(move || {
                    let mut connection: Option<(Source, Connection)> = None;
                    let mut bookmarks = BookmarkIndex::default();
                    while let Ok(mut request) = receive.recv() {
                        for newer in receive.try_iter() {
                            request = newer;
                        }
                        let cancelled = || generation.load(Ordering::Relaxed) != request.generation;
                        if cancelled() {
                            continue;
                        }
                        if !connection
                            .as_ref()
                            .is_some_and(|(source, _)| *source == request.source)
                        {
                            connection = None;
                            bookmarks = BookmarkIndex::default();
                            let path = match &request.source {
                                Source::History(path) | Source::Bookmarks(path) => path,
                            };
                            // Named in-memory bookmark databases share the private window's connection.
                            let flags = if path.to_string_lossy().starts_with("file:") {
                                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_URI
                            } else {
                                OpenFlags::SQLITE_OPEN_READ_ONLY
                            };
                            if let Ok(db) = Connection::open_with_flags(path, flags) {
                                let _ = db.busy_timeout(Duration::from_millis(100));
                                connection = Some((request.source.clone(), db));
                            }
                        }
                        let rows = connection
                            .as_ref()
                            .and_then(|(_, db)| match &request.source {
                                Source::History(_) => {
                                    history_search(db, &request.query, cancelled).ok()
                                }
                                Source::Bookmarks(_) => {
                                    bookmarks.search(db, &request.query, cancelled).ok()
                                }
                            });
                        if !cancelled() && send.send((request.generation, rows)).is_err() {
                            break;
                        }
                    }
                })
                .is_ok()
            {
                self.worker = Some(Worker { requests, results });
            }
        }
        self.worker.as_ref().is_some_and(|worker| {
            worker
                .requests
                .send(Request {
                    generation: self.generation.load(Ordering::Relaxed),
                    source,
                    query: query.to_owned(),
                })
                .is_ok()
        })
    }

    pub(super) fn ready(&mut self) -> Option<Result<Vec<(String, Choice)>, ()>> {
        let generation = self.generation.load(Ordering::Relaxed);
        let mut result = None;
        for (id, rows) in self.worker.as_ref()?.results.try_iter() {
            if id == generation {
                result = Some(rows);
            }
        }
        result.map(|rows| {
            let history = self.query.starts_with('~');
            rows.ok_or(()).map(|rows| {
                rows.into_iter()
                    .map(|(label, url)| {
                        let label = if history {
                            format!("{label}   ·   {url}")
                        } else {
                            label
                        };
                        (label, Choice::Link(url))
                    })
                    .collect()
            })
        })
    }
}

// SQLite's built-in lower() folds ASCII. Check cancellation while walking the time index,
// including when no row matches.
pub(super) fn history_search(
    db: &Connection,
    query: &str,
    cancelled: impl Fn() -> bool,
) -> rusqlite::Result<Vec<(String, String)>> {
    // Project the match instead of filtering in WHERE so even a miss yields
    // cancellation points without copying nonmatching strings into Rust.
    let mut stmt = db.prepare(
        "SELECT title,url,instr(lower(title || '   ·   ' || url),lower(?1)) > 0
        FROM visits ORDER BY visited_at DESC,id DESC",
    )?;
    let mut rows = stmt.query([query])?;
    let mut matches: Vec<(String, String)> = Vec::new();
    while let Some(row) = rows.next()? {
        if cancelled() {
            break;
        }
        if !row.get::<_, bool>(2)? {
            continue;
        }
        let url = row.get_ref(1)?.as_str()?;
        if !matches.iter().any(|(_, seen)| seen == url) {
            matches.push((row.get(0)?, url.to_owned()));
            if matches.len() == 7 {
                break;
            }
        }
    }
    Ok(matches)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_bookmarks_and_stale_results() {
        let mut library = super::super::bookmarks::Bookmarks::new();
        library.test_save("https://private.example/", "Example", "reading");
        let mut search = Search::default();
        search.begin("*absent");
        let source = Source::Bookmarks(library.location().unwrap());
        search.request(source.clone(), "absent");
        search.begin("*example");
        search.request(source, "example");
        let worker = search.worker.as_ref().unwrap();
        let rows = loop {
            let (generation, rows) = worker.results.recv_timeout(Duration::from_secs(3)).unwrap();
            if generation == search.generation.load(Ordering::Relaxed) {
                break rows.expect("bookmark database available");
            }
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1, "https://private.example/");
        search.display(vec![(rows[0].0.clone(), Choice::Link(rows[0].1.clone()))]);
        assert!(search.take("*absent", 0).is_none());
        assert!(matches!(search.take("*example",0),Some(Choice::Link(url)) if url == rows[0].1));
    }

    #[test]
    fn history_is_distinct_newest_first_and_cancellable() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE visits(id INTEGER PRIMARY KEY, title TEXT, url TEXT, visited_at INTEGER); INSERT INTO visits VALUES (1,'a','https://a',1),(2,'b','https://b',2),(3,'new a','https://a',3);").unwrap();
        let rows = history_search(&db, "", || false).unwrap();
        assert_eq!(
            rows,
            vec![
                ("new a".into(), "https://a".into()),
                ("b".into(), "https://b".into())
            ]
        );
        assert!(history_search(&db, "", || true).unwrap().is_empty());
    }
}
