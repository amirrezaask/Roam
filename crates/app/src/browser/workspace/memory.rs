use super::*;

const KEEP: usize = 12;
const IDLE: Duration = Duration::from_secs(60);
const RETRY: Duration = Duration::from_secs(300);

impl Workspace {
    fn unload_candidate(&self, now: Instant) -> Option<usize> {
        if self.tabs.len() <= KEEP {
            return None;
        }
        // Dormant session entries must never push a live tab out of the hot set.
        let mut live: Vec<_> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| {
                let id = tab.focused();
                !self.side.pending.contains(&id) && self.panes[&id].navigation().is_some()
            })
            .collect();
        if live.len() <= KEEP {
            return None;
        }
        // Enabling the preference gives all background tabs the same idle
        // timestamp. Preserve the selection order from before it was enabled.
        live.sort_unstable_by_key(|(index, tab)| (*index == self.active, tab.last_selected));
        live[..live.len() - KEEP].iter().find_map(|&(index, tab)| {
            let id = tab.focused();
            if index == self.active
                || tab.pinned
                || tab.ids().nth(1).is_some()
                || now.saturating_duration_since(tab.inactive_since?) < IDLE
                || tab
                    .checked_at
                    .is_some_and(|last| now.saturating_duration_since(last) < RETRY)
                || self.side.restoring.contains(&id)
                || self.frozen.contains(&id)
                || self.inspector_for(id).is_some()
            {
                return None;
            }
            let nav = self.panes[&id].navigation()?;
            (!nav.loading
                && !nav.back
                && !nav.forward
                && nav.error.is_none()
                && (nav.url.starts_with("https://") || nav.url.starts_with("http://")))
            .then_some(index)
        })
    }

    fn make_dormant(&mut self, index: usize) {
        let tab = &mut self.tabs[index];
        let old = tab.focused();
        // Keep the tab key, but isolate late CEF callbacks from its next page.
        let new = self.next;
        self.next += 1;
        tab.replace_focused(new);
        if tab.dial_pane == Some(old) {
            tab.dial_pane = Some(new);
        }
        let pane = self.panes.remove(&old).unwrap();
        self.panes.insert(new, pane);
        if let Some(icon) = self.side.icons.remove(&old) {
            self.side.icons.insert(new, icon);
        }
        self.side.pending.insert(new);
    }
}

impl Window {
    pub(super) fn trim_memory(&mut self, now: Instant) {
        let Some(index) = self.ws.unload_candidate(now) else {
            self.engine.cancel_unload();
            return;
        };
        let id = self.ws.tabs[index].focused();
        let url = &self.ws.panes[&id].navigation().unwrap().url;
        match self.engine.check_unload(id, url) {
            None => (),
            Some(false) => self.ws.tabs[index].checked_at = Some(now),
            Some(true) => {
                self.engine.close_pane(id);
                self.ws.make_dormant(index);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_preferences_keep_live_state() {
        let prefs: preferences::Startup = toml::from_str("restore = true\nsuspend = true").unwrap();
        assert!(!prefs.memory_saver);
    }

    #[test]
    fn only_old_single_pages_outside_the_recent_set_can_be_reclaimed() {
        let now = Instant::now();
        let mut ws = Workspace::new();
        ws.tabs.clear();
        ws.next = 100;
        ws.active = 99;
        for id in 0..100 {
            let mut tab = Tab::new(id, id);
            tab.inactive_since = Some(now - Duration::from_secs(200 - id as u64));
            tab.last_selected = now - Duration::from_secs(200 - id as u64);
            ws.tabs.push(tab);
            ws.panes.insert(
                id,
                Pane::browser(Navigation {
                    url: format!("https://example.org/{id}"),
                    ..Default::default()
                }),
            );
        }
        ws.tabs[0].pinned = true;
        ws.tabs[1].insert(201, Right);
        ws.tabs[1].focus(1);
        ws.panes.insert(201, Pane::Terminal(String::new()));
        ws.tabs[2].checked_at = Some(now);
        ws.side.restoring.insert(3);
        ws.frozen.insert(4);
        ws.panes.insert(202, Pane::Inspector { source: 5 });
        assert_eq!(ws.unload_candidate(now), Some(6));
        ws.make_dormant(6);
        assert_eq!(ws.tabs[6].key(), 6);
        assert!(ws.side.pending.contains(&100));
        assert_eq!(
            ws.panes[&100].navigation().unwrap().url,
            "https://example.org/6"
        );
        assert!(!ws.panes.contains_key(&6));
        ws.side.pending.extend(0..87);
        for tab in &mut ws.tabs[88..] {
            tab.inactive_since = Some(now);
        }
        ws.tabs[87].inactive_since = Some(now - Duration::from_secs(59));
        assert_eq!(ws.unload_candidate(now), None);
        assert_eq!(ws.unload_candidate(now + Duration::from_secs(1)), Some(87));
        ws.make_dormant(87);
        assert_eq!(ws.unload_candidate(now + IDLE), None);
    }
}
