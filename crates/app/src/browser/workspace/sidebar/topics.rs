use super::*;
use std::cell::{OnceCell, Ref, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::ops::{Deref, DerefMut};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Page {
    key: Id,
    site: String,
    title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Topic {
    pub name: String,
    pub keys: Vec<Id>,
    pub collapsed: bool,
    pub suggested: bool,
}

// Mutating the public list or any of its topics invalidates both lookup tables.
#[derive(Default)]
pub(super) struct Groups {
    topics: Vec<Topic>,
    index: OnceCell<GroupIndex>,
}

#[derive(Default)]
struct GroupIndex {
    members: HashMap<Id, usize>,
    headers: HashMap<Id, usize>,
}

impl Groups {
    fn index(&self) -> &GroupIndex {
        self.index.get_or_init(|| {
            let mut index = GroupIndex::default();
            for (position, topic) in self.topics.iter().enumerate() {
                if let Some(&key) = topic.keys.first() {
                    index.headers.entry(key).or_insert(position);
                }
                for &key in &topic.keys {
                    index.members.entry(key).or_insert(position);
                }
            }
            index
        })
    }

    pub fn replace(&mut self, topics: Vec<Topic>) {
        self.index.take();
        self.topics = topics;
    }
}

impl Deref for Groups {
    type Target = Vec<Topic>;

    fn deref(&self) -> &Self::Target {
        &self.topics
    }
}

impl DerefMut for Groups {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.index.take();
        &mut self.topics
    }
}

#[derive(PartialEq, Eq)]
struct Source {
    key: Id,
    url: String,
    title: String,
    page: Option<Page>,
}

#[derive(Default)]
struct TabPositions {
    keys: Vec<Id>,
    indices: HashMap<Id, usize>,
}

#[derive(Default)]
pub(super) struct Topics {
    pub groups: Groups,
    sources: Vec<Source>,
    refresh_needed: bool,
    positions: RefCell<TabPositions>,
    pages: Vec<Page>,
    mode: String,
    due: Option<Instant>,
    pending: Option<Receiver<String>>,
    stale: bool,
    ignored: BTreeMap<Id, String>,
}

#[derive(Deserialize)]
struct Suggestions {
    topics: Vec<Suggestion>,
}

#[derive(Deserialize)]
struct Suggestion {
    name: String,
    pages: Vec<usize>,
}

impl Topics {
    pub fn containing(&self, key: Id) -> Option<&Topic> {
        self.groups
            .index()
            .members
            .get(&key)
            .map(|&i| &self.groups[i])
    }

    pub fn header(&self, key: Id) -> Option<&Topic> {
        self.groups
            .index()
            .headers
            .get(&key)
            .map(|&i| &self.groups[i])
    }

    fn positions(&self, tabs: &[Tab]) -> Ref<'_, HashMap<Id, usize>> {
        {
            let mut positions = self.positions.borrow_mut();
            if !positions
                .keys
                .iter()
                .copied()
                .eq(tabs.iter().map(|t| t.key))
            {
                positions.keys = tabs.iter().map(|t| t.key).collect();
                positions.indices.clear();
                for (i, tab) in tabs.iter().enumerate() {
                    positions.indices.entry(tab.key).or_insert(i);
                }
            }
        }
        Ref::map(self.positions.borrow(), |positions| &positions.indices)
    }

    pub fn toggle(&mut self, key: Id) {
        if let Some(g) = self
            .groups
            .iter_mut()
            .find(|g| g.keys.first() == Some(&key))
        {
            if g.suggested {
                g.suggested = false;
            } else {
                g.collapsed = !g.collapsed;
            }
        }
    }

    pub fn expand(&mut self, key: Id) {
        if let Some(g) = self.groups.iter_mut().find(|g| g.keys.contains(&key)) {
            g.collapsed = false;
        }
    }

    // A manually grouped or pinned tab must leave its automatic topic immediately.
    pub fn forget(&mut self, key: Id) {
        for group in self.groups.iter_mut() {
            group.keys.retain(|&member| member != key);
        }
        self.groups.retain(|group| group.keys.len() >= 2);
        self.stale = true;
        self.refresh_needed = true;
    }

    pub fn dismiss(&mut self, key: Id) {
        if let Some(topic) = self.header(key) {
            let keys = topic.keys.clone();
            for page in &self.pages {
                if keys.contains(&page.key) {
                    self.ignored.insert(page.key, page.site.clone());
                }
            }
            self.groups.retain(|g| g.keys != keys);
            self.stale = true;
            self.refresh_needed = true;
        }
    }

    fn regroup(&mut self, suggestions: Vec<Suggestion>) {
        let mut used = BTreeSet::new();
        let mut groups = Vec::new();
        let mut add = |name: String, keys: Vec<Id>| {
            if keys.len() < 2 {
                return;
            }
            let old = self
                .groups
                .iter()
                .find(|g| g.keys.iter().filter(|k| keys.contains(k)).take(2).count() == 2);
            groups.push(Topic {
                name,
                keys,
                collapsed: old.is_some_and(|g| g.collapsed),
                suggested: self.mode == "Show Related Tabs" && old.is_none_or(|g| g.suggested),
            });
        };
        for s in suggestions {
            let name = s.name.split_whitespace().collect::<Vec<_>>().join(" ");
            if name.is_empty() || name.chars().count() > 48 || name.contains(char::is_control) {
                continue;
            }
            let keys: Vec<_> = self
                .pages
                .iter()
                .take(32)
                .enumerate()
                .filter(|(i, p)| s.pages.contains(&(i + 1)) && !used.contains(&p.key))
                .map(|(_, p)| p.key)
                .collect();
            if keys.len() >= 2 {
                used.extend(keys.iter().copied());
                add(name, keys);
            }
        }
        let classified = !used.is_empty();
        // Keep previously identified cross-site subjects while the next request runs.
        for old in self.groups.iter() {
            let keys: Vec<_> = self
                .pages
                .iter()
                .filter(|p| old.keys.contains(&p.key) && !used.contains(&p.key))
                .map(|p| p.key)
                .collect();
            if !classified
                && keys.len() >= 2
                && keys
                    .iter()
                    .any(|k| self.pages.iter().any(|p| p.key == *k && p.site != old.name))
            {
                used.extend(keys.iter().copied());
                add(old.name.clone(), keys);
            }
        }
        // Recover repeated proper names across sites when the model omits a pair.
        // Require an exact, case-sensitive word and ignore title suffixes (site names).
        let mut words = BTreeMap::<_, Vec<_>>::new();
        for p in &self.pages {
            if used.contains(&p.key) || p.title == p.site {
                continue;
            }
            let subject = p.title.split(['|', '—', '–']).next().unwrap_or_default();
            for word in subject.split(|c: char| !c.is_alphabetic()) {
                if word.starts_with(char::is_uppercase)
                    && word.chars().count() >= 5
                    && !matches!(
                        word,
                        "About"
                            | "Search"
                            | "Guide"
                            | "Results"
                            | "Google"
                            | "Welcome"
                            | "Video"
                            | "Apple"
                            | "Watch"
                    )
                {
                    let entries = words.entry(word).or_default();
                    if entries.last() != Some(&p.key) {
                        entries.push(p.key);
                    }
                }
            }
        }
        let mut candidates: Vec<_> = words
            .into_iter()
            .filter(|(_, keys)| keys.len() >= 2)
            .collect();
        candidates.sort_by_key(|(name, keys)| std::cmp::Reverse((keys.len(), name.len())));
        for (name, mut keys) in candidates {
            keys.retain(|k| !used.contains(k));
            if keys.len() >= 2 {
                used.extend(keys.iter().copied());
                add(name.to_owned(), keys);
            }
        }
        let mut sites = BTreeMap::<_, Vec<_>>::new();
        for p in self.pages.iter().skip(if classified { 32 } else { 0 }) {
            if !used.contains(&p.key) {
                sites.entry(&p.site).or_default().push(p.key);
            }
        }
        for (site, keys) in sites {
            add(site.clone(), keys);
        }
        self.groups.replace(groups);
    }

    fn update(&mut self, mut pages: Vec<Page>, mode: &str, now: Instant) -> bool {
        self.ignored
            .retain(|key, site| pages.iter().any(|p| p.key == *key && p.site == *site));
        pages.retain(|p| !self.ignored.contains_key(&p.key));
        if mode == "Never" {
            pages.clear();
        }
        if self.pages != pages || self.mode != mode {
            let old = self.groups.topics.clone();
            self.stale = true;
            mode.clone_into(&mut self.mode);
            // A navigation to an unrelated site invalidates previous membership.
            for g in self.groups.iter_mut() {
                g.keys.retain(|k| {
                    self.pages
                        .iter()
                        .find(|p| p.key == *k)
                        .is_none_or(|prev| pages.iter().any(|p| p.key == *k && p.site == prev.site))
                });
            }
            self.pages = pages;
            self.regroup(Vec::new());
            self.due = self
                .pages
                .first()
                .filter(|p| self.pages.iter().any(|other| other.site != p.site))
                .map(|_| now + Duration::from_secs(2));
            return self.groups.topics != old;
        }
        self.poll(now)
    }

    fn poll(&mut self, now: Instant) -> bool {
        if let Some(rx) = &self.pending {
            let json = match rx.try_recv() {
                Ok(json) => json,
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => String::new(),
            };
            self.pending = None;
            if !self.stale
                && let Ok(result) = serde_json::from_str::<Suggestions>(&json)
            {
                self.regroup(result.topics);
                return true;
            }
        }
        if self.due.is_some_and(|deadline| now >= deadline) {
            self.due = None;
            let titles = self
                .pages
                .iter()
                .take(32)
                .enumerate()
                .map(|(i, p)| format!("{}: {}", i + 1, p.title))
                .collect::<Vec<_>>()
                .join("\n");
            self.stale = false;
            self.pending = Some(browser_engine::organize_tabs(&titles));
        }
        false
    }

    fn page((key, url, title): (Id, &str, &str)) -> Option<Page> {
        let url = session::web_url(url)?;
        let site = if url.domain().is_some() {
            browser_engine::site(&url)?
        } else {
            url.host_str()?
        }
        .to_owned();
        // Never send a URL fallback (which could contain credentials or a query).
        let title = if title.is_empty() || title.contains("://") {
            site.clone()
        } else {
            title.chars().filter(|c| !c.is_control()).take(96).collect()
        };
        Some(Page { key, site, title })
    }

    fn refresh<'a>(
        &mut self,
        sources: impl Iterator<Item = (Id, &'a str, &'a str)> + Clone,
        mode: &str,
        now: Instant,
        mut extract: impl FnMut((Id, &'a str, &'a str)) -> Option<Page>,
    ) -> bool {
        let mut current = sources.clone();
        if !self.refresh_needed
            && self.mode == mode
            && self.sources.iter().all(|s| {
                current.next().is_some_and(|(key, url, title)| {
                    key == s.key && url == s.url && title == s.title
                })
            })
            && current.next().is_none()
        {
            return self.poll(now);
        }
        self.refresh_needed = false;
        let mut previous: HashMap<_, _> = std::mem::take(&mut self.sources)
            .into_iter()
            .map(|source| (source.key, source))
            .collect();
        self.sources = sources
            .map(|(key, url, title)| {
                if let Some(source) = previous.remove(&key)
                    && source.url == url
                    && source.title == title
                {
                    return source;
                }
                Source {
                    key,
                    url: url.to_owned(),
                    title: title.to_owned(),
                    page: extract((key, url, title)),
                }
            })
            .collect();
        let pages = self.sources.iter().filter_map(|s| s.page.clone()).collect();
        self.update(pages, mode, now)
    }
}

impl Workspace {
    pub(in crate::browser) fn update_topics(&mut self, now: Instant) -> bool {
        if self.side.drag.is_some() || self.side.menu.is_some() || !self.side.restoring.is_empty() {
            return false;
        }
        let mode = &self.prefs.look.topics;
        let panes = &self.panes;
        let sources = self.tabs.iter().filter_map(|t| {
            if mode == "Never"
                || t.pinned
                || t.favorite
                || t.visible_group().is_some()
                || t.ids().nth(1).is_some()
            {
                return None;
            }
            let n = panes.get(&t.focused())?.navigation()?;
            Some((t.key, n.url.as_str(), n.title.as_str()))
        });
        let changed = self.side.topics.refresh(sources, mode, now, Topics::page);
        if changed {
            self.reveal();
        }
        changed
    }

    pub(super) fn topic_rows(&self, order: &[usize]) -> Vec<Row> {
        let mut rows = Vec::new();
        let positions = self.side.topics.positions(&self.tabs);
        for &i in order {
            let t = &self.tabs[i];
            if let Some(g) = self.side.topics.containing(t.key)
                && positions.contains_key(&g.keys[0])
            {
                if g.keys[0] == t.key {
                    rows.push(Row::Topic(t.key));
                }
                if g.collapsed {
                    continue;
                }
            }
            rows.push(Row::Tab(t.key));
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const AUTO: &str = "Automatically Create Topics";

    fn pages() -> Vec<Page> {
        ["a.org", "b.org", "a.org", "b.org"]
            .into_iter()
            .enumerate()
            .map(|(i, site)| Page {
                key: i as Id + 1,
                title: format!("page {i}"),
                site: site.into(),
            })
            .collect()
    }

    #[test]
    fn accept_collapse_dismiss_and_disable() {
        let mut t = Topics::default();
        let now = Instant::now();
        t.update(pages(), "Show Related Tabs", now);
        assert!(t.header(1).unwrap().suggested);
        t.toggle(1);
        assert!(!t.header(1).unwrap().suggested);
        t.toggle(1);
        assert!(t.containing(3).unwrap().collapsed);
        t.expand(3);
        assert!(!t.header(1).unwrap().collapsed);
        t.dismiss(1);
        t.update(pages(), AUTO, now);
        assert!(t.containing(3).is_none());
        assert_eq!(t.header(2).unwrap().keys, [2, 4]);
        t.update(pages(), "Never", now);
        assert!(t.groups.is_empty() && t.due.is_none());
    }

    #[test]
    fn semantic_results_are_disjoint_and_omit_unrelated_pages() {
        let mut t = Topics::default();
        t.update(pages(), AUTO, Instant::now());
        t.regroup(vec![
            Suggestion {
                name: "  Travel  ".into(),
                pages: vec![2, 1, 1, 0, 500],
            },
            Suggestion {
                name: "Invalid".into(),
                pages: vec![2, 3, 3],
            },
        ]);
        assert_eq!(t.groups.len(), 1);
        assert_eq!(t.header(1).unwrap().keys, [1, 2]);
        assert_eq!(t.header(1).unwrap().name, "Travel");
    }

    #[test]
    fn discard_late_model_result_after_navigation() {
        let mut t = Topics::default();
        let now = Instant::now();
        let mut input = pages();
        t.update(input.clone(), AUTO, now);
        let (tx, rx) = std::sync::mpsc::channel();
        t.pending = Some(rx);
        t.stale = false;
        input[0].site = "c.org".into();
        t.update(input.clone(), AUTO, now);
        tx.send(r#"{"topics":[{"name":"old","pages":[1,2]}]}"#.into())
            .unwrap();
        t.update(input, AUTO, now);
        assert!(t.containing(1).is_none());
    }

    #[test]
    fn shared_subject_precedes_site_fallback() {
        let mut t = Topics::default();
        let mut input = pages();
        input[0].title = "Wikivoyage: Kyoto".into();
        input[1].title = "Kyoto travel".into();
        t.update(input, AUTO, Instant::now());
        assert_eq!(t.header(1).unwrap().keys, [1, 2]);
    }

    #[test]
    fn idle_refresh_reuses_pages_and_delivers_pending_results() {
        let mut t = Topics::default();
        let now = Instant::now();
        let mut sources = [
            (1, "https://a.org/", "First"),
            (2, "https://b.org/", "Second"),
            (3, "https://user:pass@invalid.org/", "Invalid"),
        ];
        let mut parses = 0;
        let mut refresh = |t: &mut Topics, sources: &[(Id, &str, &str)]| {
            t.refresh(sources.iter().copied(), AUTO, now, |source| {
                parses += 1;
                Topics::page(source)
            })
        };
        refresh(&mut t, &sources);
        let (tx, rx) = std::sync::mpsc::channel();
        t.pending = Some(rx);
        t.stale = false;
        tx.send(r#"{"topics":[{"name":"Travel","pages":[1,2]}]}"#.into())
            .unwrap();
        assert!(refresh(&mut t, &sources));
        assert_eq!(t.header(1).unwrap().keys, [1, 2]);
        sources[0].2 = "Updated title";
        refresh(&mut t, &sources);
        sources[1].1 = "https://c.org/";
        refresh(&mut t, &sources);
        assert_eq!(parses, 5);
        assert!(t.containing(3).is_none());
    }

    #[test]
    fn public_group_mutations_invalidate_both_indices() {
        let mut t = Topics::default();
        t.groups.push(Topic {
            name: "One".into(),
            keys: vec![1, 2],
            collapsed: false,
            suggested: false,
        });
        assert!(t.containing(2).is_some());
        assert!(t.header(1).is_some());
        t.groups[0].keys = vec![3, 4];
        assert!(t.containing(2).is_none());
        assert!(t.header(1).is_none());
        assert!(t.containing(4).is_some());
        assert!(t.header(3).is_some());
        t.groups.replace(Vec::new());
        assert!(t.containing(4).is_none());
    }

    #[test]
    fn dismissed_sites_stay_ignored_until_navigation_changes() {
        let mut t = Topics::default();
        let now = Instant::now();
        let mut sources = [
            (1, "https://a.org/", "First"),
            (2, "https://a.org/next", "Second"),
        ];
        t.refresh(sources.iter().copied(), AUTO, now, Topics::page);
        assert!(t.header(1).is_some());
        t.dismiss(1);
        t.refresh(sources.iter().copied(), AUTO, now, |_| {
            panic!("cached page")
        });
        assert!(t.pages.is_empty());
        sources[0].1 = "https://b.org/";
        t.refresh(sources.iter().copied(), AUTO, now, Topics::page);
        assert_eq!(t.pages.len(), 1);
        assert_eq!(t.pages[0].key, 1);
    }

    #[test]
    fn tab_positions_follow_direct_reordering_and_removal() {
        let t = Topics::default();
        let mut tabs = vec![Tab::new(1, 10), Tab::new(2, 20), Tab::new(3, 30)];
        assert_eq!(t.positions(&tabs).get(&1), Some(&0));
        tabs.swap(0, 2);
        assert_eq!(t.positions(&tabs).get(&1), Some(&2));
        tabs.pop();
        assert!(!t.positions(&tabs).contains_key(&1));
    }

    #[test]
    fn grouped_members_share_one_index_for_large_tab_sets() {
        let mut t = Topics::default();
        t.groups.replace(
            (0..100)
                .map(|i| Topic {
                    name: format!("Topic {i}"),
                    keys: vec![i * 2 + 1, i * 2 + 2],
                    collapsed: i % 2 == 0,
                    suggested: false,
                })
                .collect(),
        );
        let index = t.groups.index() as *const GroupIndex;
        for key in 1..=200 {
            assert!(t.containing(key).is_some());
            assert_eq!(t.header(key).is_some(), key % 2 == 1);
            assert_eq!(t.groups.index() as *const GroupIndex, index);
        }
    }
}
