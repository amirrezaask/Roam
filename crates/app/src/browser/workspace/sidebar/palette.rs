use super::*;
impl Window {
    pub(in crate::browser::workspace) fn results(&self, value: &str) {
        if !matches!(self.ws.side.editor, Editor::Address | Editor::New(_)) {
            return;
        }
        let labels = if let Some((kind, query)) = prefix(value.trim()) {
            self.matches(kind, query)
                .into_iter()
                .take(7)
                .map(|(s, _)| s.replace(['\r', '\n'], " "))
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            String::new()
        };
        self.engine.results(&labels);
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
        if matches!(editor, Editor::Address | Editor::New(_)) {
            if let Some((kind, query)) = prefix(input) {
                let Some((_, action)) = self.matches(kind, query).into_iter().nth(selected) else {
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
                    Choice::Tab(i) => self.activate(i, tx),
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
                    _ => self.ws.tabs[self.ws.active].group,
                };
                if !force
                    && url != HOME
                    && let Some((i, pane)) = self.ws.tabs.iter().enumerate().find_map(|(i, t)| {
                        t.ids()
                            .find(|id| self.ws.pages[id].url == url)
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
            '@' => {
                for (i, t) in self.ws.tabs.iter().enumerate() {
                    list.push((self.ws.label(t), Choice::Tab(i)))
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
enum Choice {
    Command(i32),
    Tab(usize),
    Group(Id),
}
fn prefix(input: &str) -> Option<(char, &str)> {
    let k = input.chars().next()?;
    matches!(k, '@' | '#' | '>').then(|| (k, input[1..].trim()))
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
        assert_eq!(prefix("https://example.org/#path"), None);
        assert_eq!(
            alias("!gh rust & cef").as_deref(),
            Some("https://github.com/search?q=rust+%26+cef")
        );
        assert!(alias("!unknown text").is_none());
    }
}
