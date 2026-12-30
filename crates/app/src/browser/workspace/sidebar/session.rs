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

// Track row IDs only. Deleted or renamed URLs must not survive in the journal.
// A null ID tells readers that an old URL may have disappeared from the index.
pub(super) fn initialize_history(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS visits (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            url TEXT NOT NULL,
            title TEXT NOT NULL,
            visited_at INTEGER NOT NULL DEFAULT (unixepoch())
        );
        CREATE INDEX IF NOT EXISTS visits_by_time ON visits(visited_at DESC,id DESC);
        CREATE TABLE IF NOT EXISTS visit_changes (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            visit_id INTEGER
        );
        CREATE TRIGGER IF NOT EXISTS visit_changes_trim AFTER INSERT ON visit_changes BEGIN
            DELETE FROM visit_changes WHERE seq <= NEW.seq - 4096;
        END;
        CREATE TRIGGER IF NOT EXISTS visits_changed_insert AFTER INSERT ON visits BEGIN
            INSERT INTO visit_changes(visit_id) VALUES (NEW.id);
        END;
        CREATE TRIGGER IF NOT EXISTS visits_changed_delete AFTER DELETE ON visits BEGIN
            INSERT INTO visit_changes(visit_id) VALUES (NULL);
        END;
        CREATE TRIGGER IF NOT EXISTS visits_changed_update
        AFTER UPDATE OF id,url,title,visited_at ON visits BEGIN
            INSERT INTO visit_changes(visit_id) VALUES (CASE WHEN NEW.url = OLD.url THEN NEW.id END);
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

impl Observation {
    fn matches(&self, nav: &Navigation) -> bool {
        self.url == nav.url
            && self.title == nav.title
            && self.loading == nav.loading
            && self.failed == nav.error.is_some()
    }
}

impl HistoryWriter {
    fn start(mut db: Connection) -> std::io::Result<Self> {
        let (send, receive) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("history-writer".into())
            .spawn(move || {
                // Building the URL index on an existing large profile can take
                // longer than a frame. Queries are correct even if this fails.
                if let Err(error) = db.execute_batch("CREATE INDEX IF NOT EXISTS visits_by_url_time ON visits(url,visited_at DESC,id DESC)") {
                    eprintln!("Roam history index: {error}");
                }
                let mut seen = Seen::new();
                let mut pending = VecDeque::new();
                while let Some(stop) = Self::receive(&receive, &mut pending) {
                    if !pending.is_empty()
                        && let Err(error) = Self::write(&mut db, &mut seen, &pending)
                    {
                        eprintln!("Roam history: {error}");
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
            // Ticks follow the pane map's ID order.
            next.retain(|pane, _| tick.binary_search_by_key(pane, |(id, _)| *id).is_ok());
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
            initialize_history(&db).map_err(|e| e.to_string())?;
            Ok(Self {
                #[cfg(test)]
                db: Connection::open(path).map_err(|e| e.to_string())?,
                #[cfg(test)]
                seen: BTreeMap::new(),
                writer: Some(HistoryWriter::start(db).map_err(|e| e.to_string())?),
                last_sent: Vec::new(),
            })
        })();
        match result {
            Ok(history) => Some(history),
            Err(error) => {
                eprintln!("Roam history: {error}");
                None
            }
        }
    }

    #[cfg(test)]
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

    fn tick(&mut self, panes: &BTreeMap<Id, Pane>, skip: impl Fn(Id) -> bool, quitting: bool) {
        let unchanged = panes.len() == self.last_sent.len()
            && panes
                .iter()
                .zip(&self.last_sent)
                .all(|((&id, pane), (old_id, old))| {
                    let nav = if skip(id) { None } else { pane.navigation() };
                    id == *old_id
                        && match (old, nav) {
                            (Some(old), Some(nav)) => old.matches(nav),
                            (None, None) => true,
                            _ => false,
                        }
                });
        if !unchanged {
            let tick: Tick = panes
                .iter()
                .map(|(&id, pane)| {
                    let nav = if skip(id) {
                        None
                    } else {
                        pane.navigation().map(Observation::from)
                    };
                    (id, nav)
                })
                .collect();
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
    fn search(&self, query: &str) -> rusqlite::Result<Vec<(String, String)>> {
        super::search::history_search(&self.db, query, || false)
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
    pub(in crate::browser) fn restoring_web_page(&self) -> bool {
        self.prefs.startup.restore
            && self
                .side
                .library
                .session
                .as_ref()
                .and_then(|s| s.tabs.get(s.active))
                .is_some_and(|tab| web_url(&tab.link.url).is_some())
    }

    // Reserve stable IDs and retain the saved address without starting Chromium.
    // The initial pane already exists because it is needed to start the window.
    fn stage_session_tab(
        &mut self,
        tab: SessionTab,
        group: Option<Id>,
        first: bool,
        selected: bool,
    ) -> Id {
        let id = if selected {
            0
        } else {
            let id = self.next;
            self.next += 1;
            id
        };
        if first {
            if !selected {
                self.tabs[0].replace_focused(id);
            }
        } else {
            self.tabs.push(Tab::new(self.side.key(), id));
        }
        let current = self.tabs.last_mut().unwrap();
        current.dial_pane = (!first && tab.link.url == HOME).then_some(id);
        current.name = tab.link.name;
        current.group = group;
        current.pinned = tab.pinned;
        current.favorite = tab.pinned && tab.favorite;
        self.panes.insert(
            id,
            Pane::browser(Navigation {
                url: tab.link.url,
                ..Default::default()
            }),
        );
        self.side.pending.insert(id);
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
                        .filter(|g| !g.suggested && !tab.pinned && tab.visible_group().is_none())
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

    pub(in crate::browser::workspace) fn check_group_snapshot(&self, group: Id) {
        let snapshot = self.session_snapshot();
        let encoded = serde_json::to_vec(&snapshot).unwrap();
        let restored: Session = serde_json::from_slice(&encoded).unwrap();
        assert!(restored == snapshot);
        assert!(restored.groups.iter().any(|g| g.id == group));
        assert_eq!(restored.tabs[restored.active].group, Some(group));
    }

    fn stage_session(&mut self, session: Session) -> bool {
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
                if groups.contains_key(&old) {
                    continue;
                }
                group.color %= 6;
                group.icon %= ICONS.len();
                group.id = self.side.key();
                groups.insert(old, group.id);
                self.side.groups.push(group);
            }
            let selected = tabs
                .iter()
                .position(|(original, _)| *original == session.active)
                .unwrap_or(0);
            let mut topics = BTreeMap::<Id, topics::Topic>::new();
            for (index, (_, tab)) in tabs.into_iter().enumerate() {
                // Pinned tabs live in the global section and cannot belong to a group.
                let group = if tab.pinned {
                    None
                } else {
                    tab.group.and_then(|id| groups.get(&id).copied())
                };
                let topic = tab.topic.clone();
                let pinned = tab.pinned;
                let key = self.stage_session_tab(tab, group, index == 0, index == selected);
                if let Some((topic_id, name, collapsed)) = topic
                    && !pinned
                    && group.is_none()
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
            }
            self.active = selected;
            self.side.recent = std::iter::once(self.tabs[selected].key)
                .chain(
                    self.tabs
                        .iter()
                        .rev()
                        .filter_map(|tab| (tab.key != self.tabs[selected].key).then_some(tab.key)),
                )
                .collect();
            if self.prefs.look.topics != "Never" {
                self.side
                    .topics
                    .groups
                    .replace(topics.into_values().filter(|g| g.keys.len() >= 2).collect());
            }
            self.reveal();
            return true;
        }
        false
    }
}
impl Window {
    pub(in crate::browser) fn local_tick(&mut self, restore: bool, quitting: bool) {
        if self.initial.is_some() {
            return;
        }
        let restoring = &self.ws.side.restoring;
        let pending = &self.ws.side.pending;
        if let Some(history) = &mut self.ws.side.history {
            history.tick(
                &self.ws.panes,
                |pane| restoring.contains(&pane) || pending.contains(&pane),
                quitting,
            );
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
        if !self.ws.side.pending.remove(&id) {
            return;
        }
        let nav = self.ws.panes[&id].navigation().unwrap();
        let url = nav.url.clone();
        if !self.engine.has_page(id) {
            self.engine.open_web_page(id);
        }
        self.engine.label(id, &domain(nav), &nav.icon);
        self.nav = self.ws.panes[&self.ws.id()]
            .navigation()
            .cloned()
            .unwrap_or_default();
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
        if restore
            && let Some(session) = self.ws.side.library.session.clone()
            && self.ws.stage_session(session)
        {
            self.select(tx);
            return;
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
    fn history_retries_a_contended_batch_and_flushes_in_order() {
        let path = std::env::temp_dir().join(format!(
            "roam-history-writer-{}-{:?}.sqlite3",
            std::process::id(),
            std::thread::current().id()
        ));
        let other = Connection::open(&path).unwrap();
        initialize_history(&other).unwrap();
        let mut db = Connection::open(&path).unwrap();
        db.busy_timeout(std::time::Duration::from_millis(20))
            .unwrap();
        let tick = |url: &str, title: &str| vec![(1, Some(Observation::from(&page(url, title))))];
        let ticks = VecDeque::from([
            tick("https://first.example/", "First"),
            tick("https://first.example/", "Updated"),
            tick("https://second.example/", "Second"),
        ]);
        let mut seen = Seen::new();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(HistoryWriter::write(&mut db, &mut seen, &ticks).is_err());
        assert!(seen.is_empty());
        other.execute_batch("ROLLBACK").unwrap();
        HistoryWriter::write(&mut db, &mut seen, &ticks).unwrap();
        let mut writer = HistoryWriter::start(db).unwrap();
        // A new pane and a title update are queued before shutdown.
        writer
            .send
            .send(Write::Tick(vec![(
                2,
                Some(Observation::from(&page("https://third.example/", "Third"))),
            )]))
            .unwrap();
        writer.stop();
        let rows: Vec<(String, String)> = other
            .prepare("SELECT url,title FROM visits ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![
                ("https://first.example/".into(), "Updated".into()),
                ("https://second.example/".into(), "Second".into()),
                ("https://third.example/".into(), "Third".into()),
            ]
        );
        drop(other);
        std::fs::remove_file(path).unwrap();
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
    fn restore_remaps_groups_and_keeps_selection_and_pins_separate() {
        let group = Group {
            id: 70,
            name: "Research".into(),
            color: 2,
            icon: 0,
            collapsed: true,
        };
        let tab = |url: &str, group, pinned| SessionTab {
            topic: None,
            link: Link {
                name: String::new(),
                url: url.into(),
            },
            group,
            pinned,
            favorite: pinned,
        };
        let session = Session {
            groups: vec![group.clone(), group],
            tabs: vec![
                tab("https://first.example/", Some(70), false),
                tab("https://user:pass@invalid.example/", None, false),
                tab("https://pinned.example/", Some(70), true),
                tab("https://selected.example/", Some(70), false),
                tab("https://unknown.example/", Some(999), false),
            ],
            active: 3,
        };
        let session = serde_json::from_slice(&serde_json::to_vec(&session).unwrap()).unwrap();
        let mut ws = Workspace::new();
        assert!(ws.stage_session(session));
        assert_eq!(ws.side.groups.len(), 1);
        let group = &ws.side.groups[0];
        assert_eq!(group.name, "Research");
        assert!(group.collapsed);
        assert_eq!(ws.active, 2);
        assert_eq!(ws.tabs[0].group, Some(group.id));
        assert_eq!(ws.tabs[1].group, None);
        assert!(ws.tabs[1].pinned && ws.tabs[1].favorite);
        assert_eq!(ws.tabs[2].group, Some(group.id));
        assert_eq!(ws.tabs[3].group, None);
        let snapshot = ws.session_snapshot();
        assert_eq!(snapshot.active, 2);
        assert_eq!(snapshot.tabs[2].link.url, "https://selected.example/");
        assert_eq!(snapshot.tabs[2].group, Some(group.id));
        assert!(snapshot.groups[0].collapsed);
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
        let first = ws.stage_session_tab(
            tab("https://first.example/", "First", false),
            Some(7),
            true,
            false,
        );
        let second = ws.stage_session_tab(
            tab("https://second.example/", "Second", true),
            Some(7),
            false,
            true,
        );
        ws.stage_session_tab(tab(HOME, "Blank", false), None, false, false);
        assert_ne!(first, second);
        assert_eq!(ws.side.pending.len(), 3);
        assert_eq!(ws.tabs[1].focused(), 0);
        assert_eq!(
            ws.panes[&0].navigation().unwrap().url,
            "https://second.example/"
        );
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
