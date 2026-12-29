use super::*;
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
            Row::Group(_) => [
                "New Tab in Group",
                "Rename Group",
                "Change Color",
                "Change Icon",
                "Save Group",
                "Ungroup Tabs",
                "Close Group",
                "Open in New Window",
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
        for title in &mut items {
            *title = title.replace(['\n', '\r'], " ");
        }
        self.engine.menu(&items.join("\n"));
    }
    pub(super) fn menu_action(&mut self, code: i32, tx: &mut Tx) {
        let Some(row) = self.ws.side.menu.take() else {
            return;
        };
        let mut i = (code - 1000) as usize;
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
                        self.ws.side.groups.remove(idx);
                        if i == 6 {
                            if self.ws.tabs.iter().all(|t| t.group == Some(k)) {
                                self.create_tab(HOME, None, String::new(), tx);
                            }
                            while let Some(idx) =
                                self.ws.tabs.iter().position(|t| t.group == Some(k))
                            {
                                self.activate(idx, tx);
                                self.command(29, tx);
                            }
                        } else {
                            for t in &mut self.ws.tabs {
                                if t.group == Some(k) {
                                    t.group = None
                                }
                            }
                        }
                    }
                    _ => {}
                }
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
