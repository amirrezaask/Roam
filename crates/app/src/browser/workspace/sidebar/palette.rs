use super::*;
impl Window {
    pub(in crate::browser::workspace) fn library_command(&mut self, code: i32, tx: &mut Tx) {
        let url = self.nav.url.clone();
        match code {
            57 | 63 | 64
                if self.focused_kind() != PaneKind::Browser
                    || url == HOME
                    || url.is_empty()
                    || destination(&url).is_err() =>
            {
                self.prompt(Editor::Address, "");
                self.engine.address_error("Open a website first");
            }
            57 => {
                if !self.bookmark_page() {
                    self.prompt(Editor::Address, "");
                    self.engine.address_error("Bookmarks unavailable");
                }
            }
            58 | 59 => {
                let source = if code == 58 {
                    browser_engine::Library::Bookmarks
                } else {
                    browser_engine::Library::History
                };
                self.ws.side.editor = Editor::New(None);
                self.engine.action(self.ws.id(), Action::Address);
                self.engine.show_library(source);
                self.editing = true;
                self.results(source.prefix());
                self.engine.prompt(if code == 58 {
                    "Search bookmarks by title, URL or tag"
                } else {
                    "Search browsing history"
                });
            }
            60 => {
                match std::env::current_exe().and_then(|exe| {
                    std::process::Command::new(exe)
                        .arg("--private")
                        .env("ROAM_PRIVATE", "1")
                        .spawn()
                }) {
                    Ok(mut child) => {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                    }
                    Err(e) => eprintln!("Roam private window: {e}"),
                }
            }
            61 | 62 => self.engine.downloads(code == 62),
            63 => self.engine.save_page(self.ws.id(), &url),
            64 => {
                let removed = self.ws.bookmarks.remove(&url);
                if !matches!(removed, Ok(true)) {
                    self.prompt(Editor::Address, "");
                    self.engine.address_error("No bookmark removed");
                }
            }
            _ => self.perform(Action::Page, tx),
        }
    }

    pub(in crate::browser) fn request_completion(&mut self, value: &str) {
        if self.ws.side.editor == Editor::Address
            && value.len() <= 256
            && !value.starts_with('!')
            && self.ws.side.history.is_some()
            && let Some(dir) = browser_engine::data_dir()
        {
            self.ws
                .side
                .completion
                .request(&dir.join("history.sqlite3"), value);
        }
    }

    pub(in crate::browser) fn poll_completion(&mut self) {
        if let Some(model) = self.ws.side.completion.ready()
            && self.editing
            && self.ws.side.editor == Editor::Address
        {
            self.engine.suggestions(&model);
        }
        if let Some(result) = self.ws.side.search.ready()
            && self.editing
            && matches!(self.ws.side.editor, Editor::Address | Editor::New(_))
            && self
                .engine
                .address_text()
                .is_some_and(|text| self.ws.side.search.is_current(&text))
        {
            match result {
                Ok(choices) => {
                    let labels = self.ws.side.search.display(choices);
                    self.engine.results(&labels);
                    if labels.is_empty() {
                        self.engine.library_status("No matching pages");
                    }
                }
                Err(()) => self.engine.library_status("Search unavailable"),
            }
        }
    }

    pub(in crate::browser::workspace) fn results(&mut self, value: &str) {
        self.ws.side.search.begin(value);
        if !matches!(self.ws.side.editor, Editor::Address | Editor::New(_)) {
            return;
        }
        if let Some((kind, query)) = prefix(value.trim()) {
            let source = match kind {
                '*' => self
                    .ws
                    .bookmarks
                    .location()
                    .map(super::search::Source::Bookmarks),
                '~' if self.ws.side.history.is_some() => browser_engine::data_dir()
                    .map(|dir| super::search::Source::History(dir.join("history.sqlite3"))),
                _ => None,
            };
            if matches!(kind, '*' | '~') {
                self.engine.results("");
                if let Some(source) = source
                    && self.ws.side.search.request(source, query)
                {
                    self.engine.library_status("Searching…");
                } else {
                    self.engine.library_status("Search unavailable");
                }
            } else {
                let choices = self.matches(kind, query);
                let labels = self.ws.side.search.display(choices);
                self.engine.results(&labels);
            }
        } else {
            self.request_completion(value);
        }
    }
    pub(in crate::browser::workspace) fn finish_editor(
        &mut self,
        raw: &str,
        force: bool,
        selected: usize,
        tx: &mut Tx,
    ) {
        let input = raw.trim();
        let editor = self.ws.side.editor;
        if input.is_empty() && editor == Editor::Address {
            self.perform(Action::Page, tx);
            return;
        }
        if matches!(editor, Editor::Address | Editor::New(_)) {
            if let Some((_, query)) = prefix(input) {
                let Some(action) = self.ws.side.search.take(input, selected) else {
                    self.engine.address_error("No matches");
                    return;
                };
                self.perform(Action::Page, tx);
                match action {
                    Choice::Command(code) => {
                        self.input(
                            browser_engine::Input {
                                code,
                                ..Default::default()
                            },
                            tx,
                        );
                    }
                    Choice::Link(url) => {
                        if let Ok(url) = destination(&url) {
                            self.create_tab(&url, None, String::new(), tx);
                        }
                    }
                    Choice::Terminal(id) => {
                        if let Some(i) = self
                            .ws
                            .tabs
                            .iter()
                            .position(|tab| tab.ids().any(|p| p == id))
                        {
                            self.activate(i, tx);
                            self.ws.tab_mut().focus(id);
                            self.select(tx);
                            self.engine.terminal_action(id, 111, query);
                        }
                    }
                    Choice::Tab(key) => {
                        if let Some(i) = self.ws.index(key) {
                            self.activate(i, tx);
                        }
                    }
                    Choice::Group(k) => {
                        self.ws.side.visible = true;
                        if let Some(g) = self.ws.side.groups.iter_mut().find(|g| g.id == k) {
                            g.collapsed = false;
                        }
                        if let Some(i) = self.ws.tabs.iter().position(|t| t.group == Some(k)) {
                            self.activate(i, tx);
                        }
                    }
                }
                return;
            }
            let query = alias(input).unwrap_or_else(|| input.to_owned());
            let Ok(url) = destination(&query) else {
                self.engine.address_error("Check the address and try again");
                return;
            };
            if matches!(editor, Editor::New(_)) || force {
                let group = match editor {
                    Editor::New(g) => g,
                    _ => self.ws.tabs[self.ws.active].visible_group(),
                };
                if !force
                    && url != HOME
                    && let Some((i, pane)) = self.ws.tabs.iter().enumerate().find_map(|(i, t)| {
                        t.ids()
                            .find(|id| {
                                self.ws.panes[id]
                                    .navigation()
                                    .is_some_and(|nav| nav.url == url)
                            })
                            .map(|id| (i, id))
                    })
                {
                    self.ws.tabs[i].focus(pane);
                    self.activate(i, tx);
                } else {
                    self.create_tab(&url, group, String::new(), tx);
                }
            } else {
                self.submit(&url, tx);
            }
        } else {
            if input.is_empty() && !matches!(editor, Editor::Name(_)) {
                self.engine.address_error("Enter a group name");
                return;
            }
            let name: String = input
                .chars()
                .filter(|c| !c.is_control())
                .take(100)
                .collect();
            match editor {
                Editor::Group => {
                    let k = self.new_group(name);
                    let key = self.ws.tabs[self.ws.active].key;
                    self.ws.assign(key, Some(k));
                }
                Editor::Name(k) => {
                    if let Some(i) = self.ws.index(k) {
                        self.ws.tabs[i].name = name
                    }
                }
                Editor::Rename(k) => {
                    if let Some(g) = self.ws.side.groups.iter_mut().find(|g| g.id == k) {
                        g.name = name
                    }
                }
                _ => {}
            }
            self.ws.persist();
            self.perform(Action::Page, tx);
        }
        self.ws.side.editor = Editor::Address;
    }
    fn matches(&self, kind: char, query: &str) -> Vec<(String, Choice)> {
        let mut list = Vec::new();
        match kind {
            '$' => {
                let q = query.to_lowercase();
                'terminals: for tab in &self.ws.tabs {
                    for id in tab.ids() {
                        if let Pane::Terminal(title) = &self.ws.panes[&id] {
                            if q.is_empty() {
                                list.push((title.clone(), Choice::Terminal(id)));
                            } else if let Some(line) = self
                                .engine
                                .terminal_value(id, 2)
                                .lines()
                                .rev()
                                .find(|line| line.to_lowercase().contains(&q))
                            {
                                list.push((
                                    format!("{title} · {}", line.trim()),
                                    Choice::Terminal(id),
                                ));
                            }
                            if list.len() == 7 {
                                break 'terminals;
                            }
                        }
                    }
                }
                return list;
            }
            '@' => {
                for t in &self.ws.tabs {
                    list.push((self.ws.label(t), Choice::Tab(t.key)))
                }
            }
            '#' => {
                for g in &self.ws.side.groups {
                    list.push((g.name.clone(), Choice::Group(g.id)))
                }
            }
            _ => {
                list.push(("Settings…   ⌘,".into(), Choice::Command(56)));
                let prefs = &self.ws.prefs;
                for c in &prefs.commands {
                    list.push((
                        format!("{}   {}", c.name, prefs.bindings()[&c.name].join("  ")),
                        Choice::Command(c.code),
                    ))
                }
            }
        }
        let q = query.to_lowercase();
        list.retain(|(label, _)| label.to_lowercase().contains(&q));
        list
    }
}
pub(super) enum Choice {
    Terminal(Id),
    Command(i32),
    Link(String),
    Tab(Id),
    Group(Id),
}
fn prefix(input: &str) -> Option<(char, &str)> {
    let k = input.chars().next()?;
    (matches!(k, '@' | '>' | '*' | '~' | '$') || (TAB_GROUPS && k == '#'))
        .then(|| (k, input[1..].trim()))
}
fn alias(input: &str) -> Option<String> {
    let (key, q) = input.split_once(' ')?;
    let (url, param) = match key {
        "!gh" => ("https://github.com/search", "q"),
        "!yt" => ("https://www.youtube.com/results", "search_query"),
        "!w" => ("https://en.wikipedia.org/wiki/Special:Search", "search"),
        _ => return None,
    };
    Some(Url::parse_with_params(url, [(param, q)]).ok()?.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefixes_and_safe_search_parameters() {
        assert_eq!(prefix("#  Design"), Some(('#', "Design")));
        assert_eq!(prefix("#"), Some(('#', "")));
        assert_eq!(prefix("https://example.org/#path"), None);
        assert_eq!(
            alias("!gh rust & cef").as_deref(),
            Some("https://github.com/search?q=rust+%26+cef")
        );
        assert!(alias("!unknown text").is_none());
    }
}
