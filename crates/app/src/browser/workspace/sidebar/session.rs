use super::*;
use rusqlite::{Connection, params};
use std::collections::BTreeMap;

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
    db: Connection,
    seen: BTreeMap<Id, (i64, String, String)>,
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

impl History {
    pub(super) fn open(dir: &std::path::Path) -> Option<Self> {
        let result = (|| {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let db = Connection::open(dir.join("history.sqlite3")).map_err(|e| e.to_string())?;
            db.busy_timeout(std::time::Duration::from_secs(1))
                .map_err(|e| e.to_string())?;
            Self::load(db).map_err(|e| e.to_string())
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
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS visits (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                url TEXT NOT NULL,
                title TEXT NOT NULL,
                visited_at INTEGER NOT NULL DEFAULT (unixepoch())
            ); CREATE INDEX IF NOT EXISTS visits_by_time ON visits(visited_at DESC,id DESC);",
        )?;
        Ok(Self {
            db,
            seen: BTreeMap::new(),
        })
    }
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
    fn observe(&mut self, pane: Id, nav: &Navigation) -> rusqlite::Result<()> {
        if let Some((id, previous, title)) = self.seen.get_mut(&pane)
            && previous == &nav.url
        {
            if !nav.title.trim().is_empty() && *title != nav.title {
                self.db.execute(
                    "UPDATE visits SET title = ?1 WHERE id = ?2",
                    params![nav.title, *id],
                )?;
                title.clone_from(&nav.title);
            }
            return Ok(());
        }
        let Some(url) = web_url(&nav.url) else {
            self.seen.remove(&pane);
            return Ok(());
        };
        if nav.loading || nav.error.is_some() {
            return Ok(());
        }
        let title = if nav.title.trim().is_empty() {
            url.host_str().unwrap_or(&nav.url)
        } else {
            &nav.title
        };
        self.db.execute(
            "INSERT INTO visits (url, title) VALUES (?1, ?2)",
            params![nav.url, title],
        )?;
        let id = self.db.last_insert_rowid();
        self.seen
            .insert(pane, (id, nav.url.clone(), title.to_owned()));
        Ok(())
    }
}

impl Workspace {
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
            history
                .seen
                .retain(|pane, _| self.ws.panes.contains_key(pane));
            for (&pane, state) in &self.ws.panes {
                if let Some(nav) = state.navigation()
                    && let Err(error) = history.observe(pane, nav)
                {
                    eprintln!("Ply history: {error}");
                }
            }
        }
        self.ws.side.restoring.retain(|pane| {
            self.ws
                .panes
                .get(pane)
                .and_then(Pane::navigation)
                .is_some_and(|nav| web_url(&nav.url).is_none())
        });
        if !self.ws.side.restoring.is_empty() {
            return;
        }
        if self.ws.side.path.is_none() || self.ws.side.secondary {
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
            self.ws.persist();
        }
        self.ws.side.session_synced = Some(now);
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
                    if index == 0 {
                        let first = &mut self.ws.tabs[0];
                        first.name = tab.link.name;
                        first.group = group;
                        first.pinned = tab.pinned;
                        first.favorite = tab.pinned && tab.favorite;
                        if tab.link.url != HOME {
                            self.ws.side.restoring.insert(0);
                            self.engine.navigate(0, &tab.link.url);
                        }
                    } else {
                        let needs_navigation = tab.link.url != HOME;
                        self.create_tab(&tab.link.url, group, tab.link.name, tx);
                        let last = self.ws.tabs.last_mut().unwrap();
                        last.pinned = tab.pinned;
                        last.favorite = tab.pinned && tab.favorite;
                        if needs_navigation {
                            self.ws.side.restoring.insert(last.focused());
                        }
                    }
                    if let Some((topic_id, name, collapsed)) = tab.topic
                        && !tab.pinned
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
                            .push(self.ws.tabs[index].key);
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
                self.activate(selected, tx);
                if self.ws.prefs.look.topics != "Never" {
                    self.ws.side.topics.groups =
                        topics.into_values().filter(|g| g.keys.len() >= 2).collect();
                    self.ws.reveal();
                }
                return;
            }
        }
        let pins = self.ws.side.library.pinned.clone();
        for (favorite, link) in pins {
            if !valid_link(&link.url) {
                continue;
            }
            let needs_navigation = link.url != HOME;
            self.create_tab(&link.url, None, link.name, tx);
            let tab = self.ws.tabs.last_mut().unwrap();
            tab.pinned = true;
            tab.favorite = favorite;
            if needs_navigation {
                self.ws.side.restoring.insert(tab.focused());
            }
        }
        if self.ws.tabs.len() > 1 {
            self.activate(0, tx);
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
}
