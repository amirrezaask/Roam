use super::*;
use rusqlite::{Connection, params};
use std::collections::{BTreeMap, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(super) struct Session {
    groups: Vec<Group>,
    tabs: Vec<SessionTab>,
    active: usize,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct SessionTab {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    topic: Option<(Id, String, bool)>,
    link: Link,
    group: Option<Id>,
    pinned: bool,
    favorite: bool,
}

pub(super) struct History {
    #[cfg(test)]
    db: Connection,
    writer: Option<HistoryWriter>,
    last_sent: Vec<(Id, Option<Observation>)>,
    #[cfg(test)]
    seen: BTreeMap<Id, (i64, String, String)>,
}

#[derive(Clone, PartialEq)]
struct Observation {
    url: String,
    title: String,
    loading: bool,
    failed: bool,
}

type Tick = Vec<(Id, Option<Observation>)>;
type Seen = BTreeMap<Id, (i64, String, String)>;

enum Write {
    Tick(Tick),
    Stop,
}

struct HistoryWriter {
    send: Sender<Write>,
    thread: Option<JoinHandle<()>>,
}

// Only ordinary web addresses belong in the local library.
pub(super) fn web_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

fn valid_link(value: &str) -> bool {
    value == HOME || web_url(value).is_some()
}

// Keep a bounded record of changed URLs for readers in other windows and imports.
pub(super) fn initialize_history(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS visits (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            url TEXT NOT NULL,
            title TEXT NOT NULL,
            visited_at INTEGER NOT NULL DEFAULT (unixepoch())
        );
        CREATE INDEX IF NOT EXISTS visits_by_time ON visits(visited_at DESC,id DESC);
        CREATE INDEX IF NOT EXISTS visits_by_url_time ON visits(url,visited_at DESC,id DESC);
        CREATE TABLE IF NOT EXISTS visit_changes (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            url TEXT NOT NULL
        );
        CREATE TRIGGER IF NOT EXISTS visit_changes_trim AFTER INSERT ON visit_changes BEGIN
            DELETE FROM visit_changes WHERE seq <= NEW.seq - 4096;
        END;
        CREATE TRIGGER IF NOT EXISTS visits_changed_insert AFTER INSERT ON visits BEGIN
            INSERT INTO visit_changes(url) VALUES (NEW.url);
        END;
        CREATE TRIGGER IF NOT EXISTS visits_changed_delete AFTER DELETE ON visits BEGIN
            INSERT INTO visit_changes(url) VALUES (OLD.url);
        END;
        CREATE TRIGGER IF NOT EXISTS visits_changed_update
        AFTER UPDATE OF url,title,visited_at ON visits BEGIN
            INSERT INTO visit_changes(url) VALUES (OLD.url);
            INSERT INTO visit_changes(url) SELECT NEW.url WHERE NEW.url != OLD.url;
        END;",
    )
}

impl From<&Navigation> for Observation {
    fn from(nav: &Navigation) -> Self {
        Self {
            url: nav.url.clone(),
            title: nav.title.clone(),
            loading: nav.loading,
            failed: nav.error.is_some(),
        }
    }
}

impl HistoryWriter {
    fn start(mut db: Connection) -> std::io::Result<Self> {
        let (send, receive) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("history-writer".into())
            .spawn(move || {
                let mut seen = Seen::new();
                let mut pending = VecDeque::new();
                while let Some(stop) = Self::receive(&receive, &mut pending) {
                    if !pending.is_empty()
                        && let Err(error) = Self::write(&mut db, &mut seen, &pending)
                    {
                        eprintln!("Ply history: {error}");
                    } else {
                        pending.clear();
                    }
                    if stop {
                        break;
                    }
                }
            })?;
        Ok(Self {
            send,
            thread: Some(thread),
        })
    }

    fn receive(receive: &Receiver<Write>, pending: &mut VecDeque<Tick>) -> Option<bool> {
        let first = if pending.is_empty() {
            receive.recv().ok()?
        } else {
            match receive.recv_timeout(std::time::Duration::from_secs(1)) {
                Ok(message) => message,
                Err(mpsc::RecvTimeoutError::Timeout) => return Some(false),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Some(true),
            }
        };
        let mut stop = false;
        for message in std::iter::once(first).chain(receive.try_iter()) {
            match message {
                Write::Tick(tick) => pending.push_back(tick),
                Write::Stop => stop = true,
            }
        }
        Some(stop)
    }

    fn write(db: &mut Connection, seen: &mut Seen, ticks: &VecDeque<Tick>) -> rusqlite::Result<()> {
        let tx = db.transaction()?;
        let mut next = seen.clone();
        for tick in ticks {
            next.retain(|pane, _| tick.iter().any(|(id, _)| id == pane));
            for (pane, nav) in tick {
                if let Some(nav) = nav {
                    Self::observe(&tx, &mut next, *pane, nav)?;
                }
            }
        }
        tx.commit()?;
        *seen = next;
        Ok(())
    }

    fn observe(
        db: &Connection,
        seen: &mut Seen,
        pane: Id,
        nav: &Observation,
    ) -> rusqlite::Result<()> {
        if let Some((id, previous, title)) = seen.get_mut(&pane)
            && previous == &nav.url
        {
            if !nav.title.trim().is_empty() && *title != nav.title {
                db.execute(
                    "UPDATE visits SET title = ?1 WHERE id = ?2",
                    params![nav.title, *id],
                )?;
                title.clone_from(&nav.title);
            }
            return Ok(());
        }
        let Some(url) = web_url(&nav.url) else {
            seen.remove(&pane);
            return Ok(());
        };
        if nav.loading || nav.failed {
            return Ok(());
        }
        let title = if nav.title.trim().is_empty() {
            url.host_str().unwrap_or(&nav.url)
        } else {
            &nav.title
        };
        db.execute(
            "INSERT INTO visits (url, title) VALUES (?1, ?2)",
            params![nav.url, title],
        )?;
        let id = db.last_insert_rowid();
        seen.insert(pane, (id, nav.url.clone(), title.to_owned()));
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = self.send.send(Write::Stop);
            let _ = thread.join();
        }
    }
}

impl Drop for HistoryWriter {
    fn drop(&mut self) {
        self.stop();
    }
}

impl History {
    pub(super) fn open(dir: &std::path::Path) -> Option<Self> {
        let result: Result<Self, String> = (|| {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let path = dir.join("history.sqlite3");
            let db = Connection::open(&path).map_err(|e| e.to_string())?;
            db.busy_timeout(std::time::Duration::from_secs(1))
                .map_err(|e| e.to_string())?;
            let mut history = Self::load(db).map_err(|e| e.to_string())?;
            let writer = Connection::open(path).map_err(|e| e.to_string())?;
            writer
                .busy_timeout(std::time::Duration::from_secs(1))
                .map_err(|e| e.to_string())?;
            history.writer = Some(HistoryWriter::start(writer).map_err(|e| e.to_string())?);
            Ok(history)
        })();
        match result {
            Ok(history) => Some(history),
            Err(error) => {
                eprintln!("Ply history: {error}");
                None
            }
        }
    }

    fn load(db: Connection) -> rusqlite::Result<Self> {
        initialize_history(&db)?;
        Ok(Self {
            #[cfg(test)]
            db,
            writer: None,
            last_sent: Vec::new(),
            #[cfg(test)]
            seen: BTreeMap::new(),
        })
    }

    fn tick(&mut self, tick: Tick, quitting: bool) {
        if tick != self.last_sent {
            if let Some(writer) = &self.writer
                && writer.send.send(Write::Tick(tick.clone())).is_ok()
            {
                self.last_sent = tick;
            }
        }
        if quitting && let Some(writer) = &mut self.writer {
            writer.stop();
        }
    }
    #[cfg(test)]
    // Query only the visible page, including visits committed by other windows.
    pub(super) fn search(&self, query: &str) -> rusqlite::Result<Vec<(String, String)>> {
        let mut stmt = self.db.prepare(
            "SELECT title, url FROM visits
            WHERE instr(lower(title || '   ·   ' || url),lower(?1)) > 0
            ORDER BY visited_at DESC, id DESC",
        )?;
        // Walk the time index until seven distinct matching destinations are visible.
        // Leave the visit log intact for ranking and frequency-based completion.
        let mut rows = stmt.query([query])?;
        let mut matches = Vec::new();
        while let Some(row) = rows.next()? {
            let url = row.get_ref(1)?.as_str()?;
            if !matches
                .iter()
                .any(|(_, seen): &(String, String)| seen == url)
            {
                matches.push((row.get(0)?, url.to_owned()));
                if matches.len() == 7 {
                    break;
                }
            }
        }
        Ok(matches)
    }
    #[cfg(test)]
    fn observe(&mut self, pane: Id, nav: &Navigation) -> rusqlite::Result<()> {
        let tx = self.db.transaction()?;
        let mut next = self.seen.clone();
        HistoryWriter::observe(&tx, &mut next, pane, &Observation::from(nav))?;
        tx.commit()?;
        self.seen = next;
        Ok(())
    }
}

impl Workspace {
    // Reserve stable IDs and retain the saved address without starting Chromium.
    // The initial pane already exists because it is needed to start the window.
    fn stage_session_tab(&mut self, tab: SessionTab, group: Option<Id>, first: bool) -> Id {
        let id = if first {
            self.tabs[0].focused()
        } else {
            let id = self.next;
            self.next += 1;
            self.tabs.push(Tab::new(self.side.key(), id));
            id
        };
        let current = self.tabs.last_mut().unwrap();
        current.name = tab.link.name;
        current.group = group;
        current.pinned = tab.pinned;
        current.favorite = tab.pinned && tab.favorite;
        self.panes.insert(
            id,
            Pane::browser(Navigation {
                url: tab.link.url.clone(),
                ..Default::default()
            }),
        );
        self.side.pending.insert(id, tab.link.url);
        current.key
    }

    fn session_snapshot(&self) -> Session {
        let mut tabs = Vec::new();
        let mut active = 0;
        for (index, tab) in self.tabs.iter().enumerate() {
            if let Some(link) = self.link(tab) {
                if index == self.active {
                    active = tabs.len();
                }
                tabs.push(SessionTab {
                    topic: self
                        .side
                        .topics
                        .containing(tab.key)
                        .filter(|g| !g.suggested)
                        .map(|g| (g.keys[0], g.name.clone(), g.collapsed)),
                    link,
                    group: tab.group,
                    pinned: tab.pinned,
                    favorite: tab.favorite,
                });
            }
        }
        Session {
            groups: self.side.groups.clone(),
            tabs,
            active,
        }
    }
}

impl Window {
    pub(in crate::browser) fn local_tick(&mut self, restore: bool, quitting: bool) {
        if self.initial.is_some() {
            return;
        }
        if let Some(history) = &mut self.ws.side.history {
            let tick = self
                .ws
                .panes
                .iter()
                .map(|(&pane, state)| {
                    let nav = if self.ws.side.restoring.contains(&pane)
                        || self.ws.side.pending.contains_key(&pane)
                    {
                        None
                    } else {
                        state.navigation().map(Observation::from)
                    };
                    (pane, nav)
                })
                .collect();
            history.tick(tick, quitting);
        }
        let Some(path) = self.ws.side.path.as_ref() else {
            return;
        };
        if self.ws.side.secondary || (!quitting && !self.ws.side.session_dirty) {
            return;
        }
        let now = Instant::now();
        if !quitting
            && self
                .ws
                .side
                .session_synced
                .is_some_and(|last| now.duration_since(last).as_secs() < 1)
        {
            return;
        }
        let session = restore.then(|| self.ws.session_snapshot());
        if self.ws.side.library.session != session {
            self.ws.side.library.session = session;
            // Keep the separately persisted pins in sync with the current tabs.
            let path = path.clone();
            self.ws.update_pins();
            self.ws
                .side
                .storage
                .schedule(path, self.ws.side.library.clone());
        }
        self.ws.side.session_dirty = false;
        self.ws.side.session_synced = Some(now);
    }

    // The selected pane gets its final viewport before navigation can run scripts.
    pub(in crate::browser::workspace) fn materialize_restored(&mut self, id: Id) {
        let area = self.ws.area.get();
        if area.w <= 0. || area.h <= 0. {
            return;
        }
        let Some(url) = self.ws.side.pending.remove(&id) else {
            return;
        };
        // Pane zero was created when the engine started and is kept blank while
        // another restored tab is selected.
        if id != 0 {
            self.engine.open_web_page(id);
        }
        self.engine.label(id, "New pane", &[]);
        self.nav = self.ws.panes[&id].navigation().cloned().unwrap_or_default();
        if url != HOME {
            self.ws.side.restoring.insert(id);
        }
        self.sync_native_layout(true);
        if url != HOME {
            self.engine.navigate(id, &url);
        }
    }

    pub(super) fn restore_session(&mut self, restore: bool, tx: &mut Tx) {
        if self.ws.side.secondary {
            return;
        }
        if restore && let Some(session) = self.ws.side.library.session.clone() {
            let tabs: Vec<_> = session
                .tabs
                .into_iter()
                .enumerate()
                .filter(|(_, tab)| valid_link(&tab.link.url))
                .collect();
            if !tabs.is_empty() {
                let mut groups = BTreeMap::new();
                for mut group in session.groups {
                    let old = group.id;
                    group.id = self.ws.side.key();
                    groups.insert(old, (group.id, group.collapsed));
                    self.ws.side.groups.push(group);
                }
                let mut selected = 0;
                let mut topics = BTreeMap::<Id, topics::Topic>::new();
                for (index, (original, tab)) in tabs.into_iter().enumerate() {
                    let group = tab.group.and_then(|id| groups.get(&id).map(|g| g.0));
                    let topic = tab.topic.clone();
                    let pinned = tab.pinned;
                    let key = self.ws.stage_session_tab(tab, group, index == 0);
                    if let Some((topic_id, name, collapsed)) = topic
                        && !pinned
                        && !name.is_empty()
                    {
                        topics
                            .entry(topic_id)
                            .or_insert_with(|| topics::Topic {
                                name,
                                collapsed,
                                suggested: false,
                                keys: Vec::new(),
                            })
                            .keys
                            .push(key);
                    }
                    if original == session.active {
                        selected = index;
                    }
                }
                for group in &mut self.ws.side.groups {
                    if let Some((_, collapsed)) = groups.values().find(|(id, _)| *id == group.id) {
                        group.collapsed = *collapsed;
                    }
                }
                self.ws.active = selected;
                self.ws.side.recent = std::iter::once(self.ws.tabs[selected].key)
                    .chain(self.ws.tabs.iter().rev().filter_map(|tab| {
                        (tab.key != self.ws.tabs[selected].key).then_some(tab.key)
                    }))
                    .collect();
                if self.ws.prefs.look.topics != "Never" {
                    self.ws
                        .side
                        .topics
                        .groups
                        .replace(topics.into_values().filter(|g| g.keys.len() >= 2).collect());
                }
                self.ws.reveal();
                self.select(tx);
                return;
            }
        }
        let pins = self.ws.side.library.pinned.clone();
        for (favorite, link) in pins {
            if !valid_link(&link.url) {
                continue;
            }
            self.ws.stage_session_tab(
                SessionTab {
                    topic: None,
                    link,
                    group: None,
                    pinned: true,
                    favorite,
                },
                None,
                false,
            );
        }
        if self.ws.tabs.len() > 1 {
            self.ws.side.recent = std::iter::once(self.ws.tabs[0].key)
                .chain(self.ws.tabs.iter().skip(1).rev().map(|tab| tab.key))
                .collect();
            self.ws.reveal();
            self.select(tx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(url: &str, title: &str) -> Navigation {
        Navigation {
            url: url.into(),
            title: title.into(),
            ..Default::default()
        }
    }

    #[test]
    fn history_tracks_visits_and_title_changes_in_order() {
        let mut history = History::load(Connection::open_in_memory().unwrap()).unwrap();
        history
            .observe(1, &page("https://example.org/", ""))
            .unwrap();
        history
            .observe(1, &page("https://example.org/", "Example"))
            .unwrap();
        history
            .observe(2, &page("https://example.net/", "Other"))
            .unwrap();
        history
            .observe(1, &page("https://example.org/", "Example"))
            .unwrap();
        assert_eq!(history.search("").unwrap().len(), 2);
        assert_eq!(history.search("").unwrap()[0].0, "Other");
        assert_eq!(history.search("example.org").unwrap()[0].0, "Example");
        history.observe(1, &page(HOME, "")).unwrap();
        history
            .observe(1, &page("https://example.org/", "Example"))
            .unwrap();
        let reloaded = History::load(history.db).unwrap();
        assert_eq!(
            reloaded
                .db
                .query_row("SELECT count(*) FROM visits", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            3
        );
        assert_eq!(reloaded.search("").unwrap().len(), 2);
        assert_eq!(reloaded.search("").unwrap()[0].1, "https://example.org/");
    }

    #[test]
    fn history_repeats_do_not_crowd_out_other_results() {
        let mut history = History::load(Connection::open_in_memory().unwrap()).unwrap();
        for i in 0..10 {
            history
                .observe(i, &page(&format!("https://example.org/{i}"), "Older"))
                .unwrap();
        }
        for i in 10..25 {
            history
                .observe(
                    i,
                    &page("https://example.org/latest", &format!("Title {i}")),
                )
                .unwrap();
        }
        let rows = history.search("").unwrap();
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[0].0, "Title 24");
        assert_eq!(rows[1].1, "https://example.org/9");
        assert_eq!(history.search("Title 11").unwrap().len(), 1);
    }

    #[test]
    fn older_imports_do_not_hide_recent_local_visits() {
        let mut history = History::load(Connection::open_in_memory().unwrap()).unwrap();
        history
            .observe(1, &page("https://recent.example/", "Recent"))
            .unwrap();
        history.db.execute("INSERT INTO visits(url,title,visited_at) VALUES('https://old.example/','Older',100)",[]).unwrap();
        assert_eq!(history.search("").unwrap()[0].0, "Recent");
    }

    #[test]
    fn history_and_sessions_exclude_unsafe_addresses() {
        let mut history = History::load(Connection::open_in_memory().unwrap()).unwrap();
        for url in [
            HOME,
            "file:///tmp/private",
            "https://user:pass@example.org/",
            "javascript:alert(1)",
        ] {
            history.observe(1, &page(url, "")).unwrap();
            assert!(history.search("").unwrap().is_empty());
            assert_eq!(valid_link(url), url == HOME);
        }
        let mut loading = page("https://example.org/", "Example");
        loading.loading = true;
        history.observe(1, &loading).unwrap();
        assert!(history.search("").unwrap().is_empty());
    }

    #[test]
    fn snapshot_keeps_active_tab_and_groups_without_splits() {
        let mut ws = Workspace::new();
        ws.panes
            .insert(0, Pane::browser(page("https://example.org/", "First")));
        ws.tabs.push(Tab::new(1, 1));
        ws.panes
            .insert(1, Pane::browser(page("https://example.net/", "Second")));
        ws.panes.insert(2, Pane::Inspector { source: 1 });
        ws.panes.insert(3, Pane::Metal);
        ws.tabs[1].insert(2, Right);
        ws.tabs[1].insert(3, Down);
        ws.tabs.push(Tab::new(2, 4));
        ws.panes.insert(4, Pane::Metal);
        ws.tabs[1].group = Some(7);
        ws.side.groups.push(Group {
            id: 7,
            name: "Research".into(),
            color: 2,
            icon: 0,
            collapsed: true,
        });
        ws.active = 1;
        let snapshot = ws.session_snapshot();
        let bytes = serde_json::to_vec(&snapshot).unwrap();
        let restored: Session = serde_json::from_slice(&bytes).unwrap();
        assert!(restored == snapshot);
        assert_eq!(restored.tabs.len(), 2);
        assert_eq!(restored.tabs[1].link.url, "https://example.net/");
        assert_eq!(restored.active, 1);
        assert_eq!(restored.tabs[1].group, Some(7));
        assert!(restored.groups[0].collapsed);
    }

    #[test]
    fn staged_tabs_keep_addresses_and_metadata_in_snapshots() {
        let mut ws = Workspace::new();
        let tab = |url: &str, name: &str, pinned| SessionTab {
            topic: None,
            link: Link {
                name: name.into(),
                url: url.into(),
            },
            group: Some(7),
            pinned,
            favorite: true,
        };
        let first =
            ws.stage_session_tab(tab("https://first.example/", "First", false), Some(7), true);
        let second = ws.stage_session_tab(
            tab("https://second.example/", "Second", true),
            Some(7),
            false,
        );
        ws.stage_session_tab(tab(HOME, "Blank", false), None, false);
        assert_ne!(first, second);
        assert_eq!(ws.side.pending.len(), 3);
        assert_eq!(ws.side.pending[&0], "https://first.example/");
        ws.active = 1;
        let snapshot = ws.session_snapshot();
        assert_eq!(snapshot.active, 1);
        assert_eq!(snapshot.tabs.len(), 3);
        assert_eq!(snapshot.tabs[0].link.url, "https://first.example/");
        assert!(!snapshot.tabs[0].favorite);
        assert_eq!(snapshot.tabs[1].link.name, "Second");
        assert!(snapshot.tabs[1].pinned && snapshot.tabs[1].favorite);
        assert_eq!(snapshot.tabs[1].group, Some(7));
        assert_eq!(snapshot.tabs[2].link.url, HOME);
    }
}
