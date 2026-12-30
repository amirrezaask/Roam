use super::*;

type BookmarkVersion = (Option<std::path::PathBuf>, u64, i64);
type MenuLinks = Vec<(String, String)>;

#[derive(Default)]
struct MenuCache {
    bookmarks: Option<(BookmarkVersion, MenuLinks)>,
    history: Option<(std::path::PathBuf, rusqlite::Connection, i64, MenuLinks)>,
}

thread_local! {
    static MENU_CACHE: std::cell::RefCell<MenuCache> = std::cell::RefCell::default();
}

fn menu_rows(db: &rusqlite::Connection, query: &str) -> MenuLinks {
    let Ok(mut statement) = db.prepare(query) else {
        return Vec::new();
    };
    let Ok(rows) = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    }) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for (title, url) in rows.flatten() {
        if session::web_url(&url).is_none() || result.iter().any(|(_, seen)| seen == &url) {
            continue;
        }
        let title = if title.trim().is_empty() {
            url.clone()
        } else {
            title.replace(['\n', '\r'], " ")
        };
        result.push((title, url));
        if result.len() == 30 {
            break;
        }
    }
    result
}

impl Workspace {
    pub(in crate::browser::workspace) fn menu_bookmarks(&self) -> MenuLinks {
        let Ok(db) = self.bookmarks.connection() else {
            return Vec::new();
        };
        let version = db
            .query_row("PRAGMA data_version", [], |row| row.get(0))
            .unwrap_or_default();
        let key = (
            self.bookmarks.location(),
            self.bookmarks.revision(),
            version,
        );
        MENU_CACHE.with_borrow_mut(|cache| {
            if let Some((old, rows)) = &cache.bookmarks
                && *old == key
            {
                return rows.clone();
            }
            let rows = menu_rows(
                db,
                "SELECT title,url FROM bookmarks ORDER BY rowid DESC LIMIT 100",
            );
            cache.bookmarks = Some((key, rows.clone()));
            rows
        })
    }

    pub(in crate::browser::workspace) fn menu_history(&self) -> MenuLinks {
        if browser_engine::private_window() {
            return Vec::new();
        }
        let Some(path) = browser_engine::data_dir().map(|dir| dir.join("history.sqlite3")) else {
            return Vec::new();
        };
        MENU_CACHE.with_borrow_mut(|cache| {
            if cache.history.as_ref().is_none_or(|(old, ..)| *old != path) {
                cache.history = rusqlite::Connection::open_with_flags(
                    &path,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                )
                .ok()
                .map(|db| (path, db, -1, Vec::new()));
            }
            let Some((_, db, version, rows)) = cache.history.as_mut() else {
                return Vec::new();
            };
            let current = db
                .query_row("PRAGMA data_version", [], |row| row.get(0))
                .unwrap_or_default();
            if current != *version {
                *rows = menu_rows(
                    db,
                    "SELECT title,url FROM visits ORDER BY visited_at DESC,id DESC LIMIT 300",
                );
                *version = current;
            }
            rows.clone()
        })
    }

    pub(in crate::browser::workspace) fn menu_closed(&self) -> MenuLinks {
        if browser_engine::private_window() {
            return Vec::new();
        }
        self.closed
            .iter()
            .rev()
            .filter_map(|closed| {
                let (title, url) = match closed {
                    Closed::Pane(url) => (url.as_str(), url.as_str()),
                    Closed::Tab { name, urls, .. } => (name.as_str(), urls.first()?.as_str()),
                };
                session::web_url(url)?;
                Some((
                    if title.is_empty() {
                        url.to_owned()
                    } else {
                        title.replace(['\n', '\r'], " ")
                    },
                    url.to_owned(),
                ))
            })
            .take(30)
            .collect()
    }
}

impl Window {
    pub(in crate::browser::workspace) fn menu_links(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        while let Some(url) = self.engine.take_menu_url() {
            let Ok(url) = destination(&url) else { continue };
            if self.focused_kind() == PaneKind::Browser {
                self.submit(&url, tx);
            } else {
                self.create_tab(&url, None, String::new(), tx);
            }
            changed = true;
        }
        changed
    }
}

const LIBRARY_ACTIONS: &[(&str, i32)] = &[
    ("Bookmark Page…", 57),
    ("Search Bookmarks…", 58),
    ("Search History…", 59),
    ("New Private Window", 60),
    ("Downloads", 61),
    ("Downloads Manager", 62),
    ("Save Page…", 63),
];
impl Window {
    pub(super) fn show_menu(&mut self, row: Row) {
        if !TAB_GROUPS && matches!(row, Row::Group(_) | Row::Add) {
            return;
        }
        self.ws.side.menu = Some(row);
        self.ws.side.hide_at = None;
        let mut items: Vec<String> = match row {
            Row::Picker => self.ws.picker_items(),
            Row::Reading => vec![
                "Show Reading List…".into(),
                if reading::expanded() {
                    "Collapse Reading List"
                } else {
                    "Expand Reading List"
                }
                .into(),
            ],
            Row::ReadingItem(id) => vec![
                "Open Page".into(),
                if reading::is_read(id).unwrap_or(false) {
                    "Mark as Unread"
                } else {
                    "Mark as Read"
                }
                .into(),
                "Remove from Reading List".into(),
            ],
            Row::Topic(key) => {
                let Some(g) = self.ws.side.topics.header(key) else {
                    return;
                };
                let action = if g.suggested {
                    "Create Topic"
                } else if g.collapsed {
                    "Expand Topic"
                } else {
                    "Collapse Topic"
                };
                vec![action.into(), "Ungroup Tabs".into(), "Close Tabs".into()]
            }
            Row::Group(k) => [
                "New Tab in Group",
                "Rename Group",
                "Change Color",
                "Change Icon",
                "Save Group",
                "Ungroup Tabs",
                "Close Group",
                "Open in New Window",
                if self.ws.group(k).is_some_and(|g| g.collapsed) {
                    "Expand Group"
                } else {
                    "Collapse Group"
                },
            ]
            .map(String::from)
            .to_vec(),
            Row::Tab(k) => {
                let t = &self.ws.tabs[self.ws.index(k).unwrap()];
                let mut v = [
                    "Rename Tab",
                    if t.pinned && !t.favorite {
                        "Unpin Tab"
                    } else {
                        "Pin Tab"
                    },
                    if t.favorite {
                        "Remove Favorite"
                    } else {
                        "Add to Favorites"
                    },
                    "Close Tab",
                ]
                .map(String::from)
                .to_vec();
                if TAB_GROUPS {
                    v.extend(["Move to Ungrouped".into(), "Move to New Group…".into()]);
                    v.extend(
                        self.ws
                            .side
                            .groups
                            .iter()
                            .map(|g| format!("Move to {}", g.name)),
                    );
                } else if k != self.ws.tabs[self.ws.active].key
                    && self.focused_kind() == PaneKind::Browser
                {
                    v.push("Move Current Page Here as Split".into());
                }
                v
            }
            _ => [
                "New Group…",
                "Keep Sidebar Visible",
                "Reveal on Hover",
                "Shortcut Only",
                if self.ws.side.right() {
                    "Move Sidebar Left"
                } else {
                    "Move Sidebar Right"
                },
            ]
            .map(String::from)
            .to_vec(),
        };
        if row == Row::Options {
            let mode = match self.ws.side.library.mode {
                Mode::Fixed => 1,
                Mode::Hover => 2,
                Mode::Shortcut => 3,
            };
            items[mode].insert_str(0, "✓  ");
            let switch = self.ws.side.library.switching;
            for (mode, label) in [
                (Switching::Immediate, "Switch Immediately"),
                (Switching::Preview, "Preview in Sidebar Order"),
                (Switching::Recent, "Preview Recently Used"),
            ] {
                items.push(if mode == switch {
                    format!("✓  {label}")
                } else {
                    label.into()
                });
            }

            if TAB_GROUPS {
                items.extend(
                    self.ws
                        .side
                        .library
                        .saved
                        .iter()
                        .map(|(g, _)| format!("Open Saved · {}", g.name)),
                );
            } else {
                items.remove(0);
            }
            items.extend(LIBRARY_ACTIONS.iter().map(|(name, _)| (*name).to_owned()));
        }
        // The native menu receives explicit actions and state. Group IDs remain
        // stable when groups are reordered while a menu is open.
        let mut entries = Vec::new();
        for (index, title) in items.iter().enumerate() {
            if matches!(row, Row::Tab(_)) && matches!(index, 3 | 4)
                || matches!(row, Row::Group(_)) && matches!(index, 4 | 5 | 7)
                || row == Row::Options && matches!(index, 1 | 4 | 5 | 8)
            {
                entries.push(serde_json::json!({"separator":true}));
            }
            let checked = title.starts_with("✓  ");
            let title = title
                .strip_prefix("✓  ")
                .unwrap_or(title)
                .replace(['\n', '\r'], " ");
            let action = match row {
                Row::Tab(_) if index >= 6 && TAB_GROUPS => self
                    .ws
                    .side
                    .groups
                    .get(index - 6)
                    .and_then(|g| i32::try_from(g.id).ok())
                    .and_then(|id| 1_000_000_i32.checked_add(id))
                    .filter(|&id| id < 1_000_000_000),
                Row::Options if index >= 8 && index < 8 + self.ws.side.library.saved.len() => self
                    .ws
                    .side
                    .library
                    .saved
                    .get(index - 8)
                    .and_then(|(g, _)| i32::try_from(g.id).ok())
                    .and_then(|id| 1_000_000_000_i32.checked_add(id)),
                Row::Options if index >= 8 + self.ws.side.library.saved.len() => LIBRARY_ACTIONS
                    .get(index - 8 - self.ws.side.library.saved.len())
                    .map(|(_, code)| 10_000 + code),
                _ => Some(1000 + index as i32),
            };
            let Some(action) = action else { continue };
            let icon = match row {
                Row::Tab(_) => match index {
                    0 => "pencil",
                    1 => "pin",
                    2 => "star",
                    3 => "xmark",
                    _ => "folder",
                },
                Row::Group(_) => match index {
                    0 => "plus",
                    1 => "pencil",
                    2 => "paintpalette",
                    3 => "square.grid.2x2",
                    4 => "square.and.arrow.down",
                    5 => "folder",
                    6 => "xmark",
                    7 => "macwindow",
                    _ => "chevron.down",
                },
                Row::Topic(_) => "folder",
                _ => "",
            };
            let shortcut_code = match row {
                Row::Tab(_) if index == 0 => Some(35),
                Row::Tab(_) if index == 3 => Some(29),
                Row::Options if index == 0 => Some(34),
                Row::Options if (10_000..1_000_000).contains(&action) => Some(action - 10_000),
                _ => None,
            };
            let enabled = match row {
                Row::Tab(key) if index == 4 => self
                    .ws
                    .index(key)
                    .is_some_and(|i| self.ws.tabs[i].group.is_some()),
                Row::Tab(key) if index >= 6 && TAB_GROUPS => self.ws.index(key).is_some_and(|i| {
                    self.ws.tabs[i].group != self.ws.side.groups.get(index - 6).map(|g| g.id)
                }),
                Row::Group(key) if matches!(index, 4 | 7) => {
                    self.ws.tabs.iter().any(|t| t.group == Some(key))
                }
                _ => true,
            };
            entries.push(serde_json::json!({"title":title,"action":action,"icon":icon,"checked":checked,"enabled":enabled,"shortcutCode":shortcut_code}));
        }
        self.engine
            .menu(&serde_json::to_string(&entries).expect("menu entries are serializable"));
    }
    pub(super) fn menu_action(&mut self, code: i32, tx: &mut Tx) {
        let Some(row) = self.ws.side.menu.take() else {
            return;
        };
        if row == Row::Options && (10_000..1_000_000).contains(&code) {
            self.library_command(code - 10_000, tx);
            return;
        }
        let mut i = if code >= 1_000_000_000 && row == Row::Options {
            let Some(index) = self
                .ws
                .side
                .library
                .saved
                .iter()
                .position(|(g, _)| g.id == (code - 1_000_000_000) as Id)
            else {
                return;
            };
            8 + index
        } else if code >= 1_000_000 && matches!(row, Row::Tab(_)) {
            let Row::Tab(key) = row else { return };
            let id = (code - 1_000_000) as Id;
            if self.ws.group(id).is_some() {
                self.ws.assign(key, Some(id));
                self.ws.persist();
            }
            return;
        } else if code >= 1000 {
            (code - 1000) as usize
        } else {
            return;
        };
        if !TAB_GROUPS {
            match row {
                Row::Add | Row::Group(_) => return,
                Row::Tab(k) if i >= 4 => {
                    if i == 4
                        && self.focused_kind() == PaneKind::Browser
                        && let Some(target) = self.ws.index(k)
                    {
                        self.ws.transfer(target);
                        self.ws.reveal();
                        self.select(tx);
                        self.ws.persist();
                    }
                    return;
                }
                // Options skips New Group and the saved-group section.
                Row::Options if i >= 7 => {
                    if let Some(&(_, action)) = LIBRARY_ACTIONS.get(i - 7) {
                        self.library_command(action, tx);
                    }
                    return;
                }
                Row::Options => i += 1,
                _ => {}
            }
        }
        match row {
            Row::Picker => self.pick(i, tx),
            Row::Reading => match i {
                0 => self.show_reading_list(tx),
                1 => reading::toggle_expanded(),
                _ => {}
            },
            Row::ReadingItem(id) => match i {
                0 => self.open_reading_item(id, tx),
                1 => self.toggle_reading_item(id),
                2 => self.remove_reading_item(id),
                _ => {}
            },
            Row::Topic(key) => match i {
                0 => self.ws.side.topics.toggle(key),
                1 => self.ws.side.topics.dismiss(key),
                2 => {
                    let Some(group) = self.ws.side.topics.header(key) else {
                        return;
                    };
                    let keys = group.keys.clone();
                    if self.ws.tabs.iter().all(|t| keys.contains(&t.key)) {
                        self.create_tab(HOME, None, String::new(), tx);
                    }
                    for key in keys {
                        if let Some(idx) = self.ws.index(key) {
                            self.close_tab(idx, tx);
                        }
                    }
                }
                _ => {}
            },
            Row::Tab(k) => {
                let Some(idx) = self.ws.index(k) else { return };
                let t = &self.ws.tabs[idx];
                match i {
                    0 => self.prompt(Editor::Name(k), &self.ws.label(t)),
                    1 | 2 => {
                        let t = &mut self.ws.tabs[idx];
                        t.pinned = !(t.pinned && t.favorite == (i == 2));
                        t.favorite = t.pinned && i == 2;
                        if TAB_GROUPS {
                            t.group = None;
                        }
                        self.ws.side.topics.forget(k);
                    }
                    3 => {
                        self.close_tab(idx, tx);
                    }
                    4 => self.ws.assign(k, None),
                    5 => {
                        self.activate(idx, tx);
                        self.prompt(Editor::Group, "");
                    }
                    _ => {
                        if let Some(g) = self.ws.side.groups.get(i - 6) {
                            self.ws.assign(k, Some(g.id));
                        }
                    }
                }
                self.ws.persist();
            }
            Row::Group(k) => {
                let Some(idx) = self.ws.side.groups.iter().position(|g| g.id == k) else {
                    return;
                };
                let group = &self.ws.side.groups[idx];
                match i {
                    0 => self.create_tab(HOME, Some(k), String::new(), tx),
                    1 => self.prompt(Editor::Rename(k), &group.name.clone()),
                    2 => self.ws.side.groups[idx].color = (group.color + 1) % 6,
                    3 => self.ws.side.groups[idx].icon = (group.icon + 1) % ICONS.len(),
                    4 | 7 => {
                        let links: Vec<_> = self
                            .ws
                            .tabs
                            .iter()
                            .filter(|t| t.group == Some(k))
                            .filter_map(|t| self.ws.link(t))
                            .collect();
                        if i == 7 {
                            self.open_window(group, &links);
                            return;
                        }
                        let group = group.clone();
                        self.ws
                            .side
                            .library
                            .saved
                            .retain(|(g, _)| g.name != group.name);
                        self.ws.side.library.saved.push((group, links));
                        self.ws.side.saved_groups_changed();
                        self.ws.persist();
                    }
                    5 | 6 => {
                        let keys: Vec<_> = self
                            .ws
                            .tabs
                            .iter()
                            .filter(|t| t.group == Some(k))
                            .map(|t| t.key)
                            .collect();
                        if i == 6 {
                            // A running job needs its own confirmation. Keep the group
                            // intact until that confirmation has been resolved.
                            if let Some(index) = keys
                                .iter()
                                .filter_map(|&key| self.ws.index(key))
                                .find(|&index| {
                                    self.ws.tabs[index]
                                        .ids()
                                        .any(|id| self.engine.job_running(id))
                                })
                            {
                                self.close_tab(index, tx);
                                return;
                            }
                            if keys.len() == self.ws.tabs.len() {
                                self.create_tab(HOME, None, String::new(), tx);
                            }
                            for key in keys {
                                if let Some(index) = self.ws.index(key) {
                                    self.close_tab(index, tx);
                                }
                            }
                        } else {
                            for key in keys {
                                self.ws.assign(key, None);
                            }
                        }
                        self.ws.side.groups.remove(idx);
                    }
                    8 => self.ws.side.groups[idx].collapsed = !group.collapsed,
                    _ => {}
                }
                self.ws.persist();
            }
            _ => {
                match i {
                    0 => self.prompt(Editor::Group, ""),
                    1..=3 => {
                        self.ws.side.library.mode =
                            [Mode::Fixed, Mode::Hover, Mode::Shortcut][i - 1];
                        self.ws.side.visible = i == 1;
                    }
                    4 => self.ws.side.library.right = !self.ws.side.right(),
                    5..=7 => {
                        self.ws.side.library.switching =
                            [Switching::Immediate, Switching::Preview, Switching::Recent][i - 5]
                    }
                    _ if i >= 8 + self.ws.side.library.saved.len() => {
                        if let Some(&(_, code)) =
                            LIBRARY_ACTIONS.get(i - 8 - self.ws.side.library.saved.len())
                        {
                            self.library_command(code, tx);
                        }
                        return;
                    }
                    _ => {
                        if let Some((mut g, links)) = self.ws.side.library.saved.get(i - 8).cloned()
                        {
                            let id = self.ws.side.key();
                            g.id = id;
                            g.collapsed = false;
                            self.ws.side.groups.push(g);
                            for l in links {
                                if let Ok(url) = destination(&l.url) {
                                    self.create_tab(&url, Some(id), l.name, tx);
                                }
                            }
                        }
                    }
                }
                self.ws.persist();
            }
        }
    }
    fn open_window(&self, group: &Group, links: &[Link]) {
        use std::process::{Command, Stdio};
        if links.is_empty() {
            return;
        }
        let result = std::env::current_exe().and_then(|exe| {
            Command::new(exe)
                .arg("--open-group")
                .envs(browser_engine::private_window().then_some(("ROAM_PRIVATE", "1")))
                .stdin(Stdio::piped())
                .spawn()
        });
        match result {
            Ok(mut child) => {
                let group = group.clone();
                let links = links.to_vec();
                std::thread::spawn(move || {
                    if let Some(pipe) = child.stdin.take()
                        && let Err(e) = serde_json::to_writer(pipe, &(group, links))
                    {
                        eprintln!("Roam group: {e}")
                    }
                    let _ = child.wait();
                });
            }
            Err(e) => eprintln!("Roam window: {e}"),
        }
    }
    pub(in crate::browser::workspace) fn incoming(&mut self, tx: &mut Tx) {
        if !TAB_GROUPS || std::env::args().nth(1).as_deref() != Some("--open-group") {
            return;
        }
        if let Ok((mut group, links)) =
            serde_json::from_reader::<_, (Group, Vec<Link>)>(std::io::stdin())
        {
            let id = self.ws.side.key();
            group.id = id;
            group.collapsed = false;
            self.ws.side.groups.push(group);
            self.ws.side.visible = true;
            for l in links {
                if let Ok(url) = destination(&l.url) {
                    self.create_tab(&url, Some(id), l.name, tx);
                }
            }
        }
    }
}
