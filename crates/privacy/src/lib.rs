//! Policy shared by CEF's UI and IO callbacks. Network callbacks never fetch lists.
mod lists;
use adblock::{Engine, request::Request};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Mutex, OnceLock, RwLock},
    time::{Duration, Instant},
};
use url::Url;

const BASE: &str = include_str!("default.txt");
// Only these public presets may cross the Git boundary. Custom sources can
// contain credentials in any URL component, including the host or path.
const PORTABLE_LISTS: [&str; 2] = [
    "https://easylist.to/easylist/easylist.txt",
    "https://easylist.to/easylist/easyprivacy.txt",
];
const MAX_PORTABLE_BYTES: usize = 4096;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PortableFilters {
    version: u8,
    lists: Vec<String>,
}

impl PortableFilters {
    fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_PORTABLE_BYTES {
            return Err("Portable filter settings exceed the size limit".into());
        }
        let filters: Self = serde_json::from_slice(bytes)
            .map_err(|_| "Invalid portable filter settings".to_owned())?;
        if filters.version != 1
            || !valid_sources(&filters.lists)
            || filters.lists.iter().enumerate().any(|(index, source)| {
                !is_portable(source) || filters.lists[..index].contains(source)
            })
        {
            return Err("Invalid portable filter settings".into());
        }
        Ok(filters)
    }
}

fn is_portable(source: &str) -> bool {
    PORTABLE_LISTS.contains(&source)
}
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Exceptions {
    pub ads: bool,
    pub cookies: bool,
    pub http: bool,
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    sites: BTreeMap<String, Exceptions>,
    lists: Vec<String>,
}
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Change {
    host: String,
    exceptions: Option<Exceptions>,
    lists: Option<Vec<String>>,
    force: bool,
}

/// Validate a source without opening it or making a network request.
pub fn validate_source(source: &str) -> Result<(), String> {
    lists::validate_source(source)
}

struct Rules {
    engine: Engine,
    classes: Vec<String>,
    ids: Vec<String>,
}
impl Rules {
    fn build(extra: Vec<String>) -> Self {
        let mut text = BASE.to_owned();
        for list in extra {
            text.push('\n');
            text.push_str(&list);
        }
        let mut classes = vec![];
        let mut ids = vec![];
        for line in text.lines() {
            if let Some(selector) = line.strip_prefix("##") {
                let mut chars = selector.chars();
                let kind = chars.next();
                let name: String = chars
                    .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                    .collect();
                if !name.is_empty() {
                    match kind {
                        Some('.') => classes.push(name),
                        Some('#') => ids.push(name),
                        _ => {}
                    }
                }
            }
        }
        Self {
            engine: Engine::new_with_list_text(text),
            classes,
            ids,
        }
    }
    fn selectors(&self, page: &str) -> Vec<String> {
        let resources = self.engine.url_cosmetic_resources(page);
        let mut result = resources.hide_selectors;
        if !resources.generichide {
            result.extend(self.engine.hidden_class_id_selectors(
                &self.classes,
                &self.ids,
                &resources.exceptions,
            ));
        }
        result
            .into_iter()
            .filter(|s| {
                !s.contains(['{', '}', '@', '\\', ';']) && !s.to_ascii_lowercase().contains("url(")
            })
            .collect()
    }
}
struct State {
    config: Config,
    rules: Rules,
    status: String,
    generation: u64,
}
struct Update {
    last: Option<Instant>,
    busy: bool,
    force: bool,
}
pub struct Guard {
    state: RwLock<State>,
    config_write: Mutex<()>,
    dir: Option<PathBuf>,
    update: Mutex<Update>,
}
static GUARD: OnceLock<Guard> = OnceLock::new();
pub fn start(dir: Option<PathBuf>) -> &'static Guard {
    GUARD.get_or_init(|| Guard::new(dir))
}
pub fn guard() -> &'static Guard {
    GUARD
        .get()
        .expect("privacy initialized before browser creation")
}

pub fn host(url: &str) -> String {
    Url::parse(url)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .and_then(|u| u.host_str().map(|h| h.trim_end_matches('.').to_owned()))
        .unwrap_or_default()
}
fn site(host: &str) -> &str {
    psl::domain_str(host).unwrap_or(host)
}

fn valid_sources(sources: &[String]) -> bool {
    sources.len() <= 8 && sources.iter().all(|s| lists::validate_source(s).is_ok())
}

impl Guard {
    fn new(dir: Option<PathBuf>) -> Self {
        let config: Config = dir
            .as_ref()
            .and_then(|d| std::fs::read(d.join("privacy.json")).ok())
            .and_then(|bytes| serde_json::from_slice::<Config>(&bytes).ok())
            .filter(|config| valid_sources(&config.lists))
            .unwrap_or_default();
        let state = State {
            config,
            rules: Rules::build(vec![]),
            status: "Built-in rules active".into(),
            generation: 0,
        };
        Self {
            dir,
            state: RwLock::new(state),
            config_write: Mutex::new(()),
            update: Mutex::new(Update {
                last: None,
                busy: false,
                force: false,
            }),
        }
    }
    fn exceptions(&self, host: &str) -> Exceptions {
        self.state
            .read()
            .unwrap()
            .config
            .sites
            .get(host)
            .copied()
            .unwrap_or_default()
    }
    pub fn allow_cookie(&self, page: &str, target: &str) -> bool {
        let from = host(page);
        let to = host(target);
        !from.is_empty()
            && !to.is_empty()
            && (site(&from) == site(&to) || self.exceptions(&from).cookies)
    }
    pub fn upgrade(&self, raw: &str) -> Option<String> {
        let mut url = Url::parse(raw).ok()?;
        let h = url.host_str()?.trim_end_matches('.');
        if url.scheme() != "http"
            || url.port().is_some()
            || h == "localhost"
            || h.ends_with(".localhost")
            || h.ends_with(".local")
            || !h.contains('.')
            || h.parse::<std::net::IpAddr>().is_ok()
            || self.exceptions(h).http
        {
            return None;
        }
        url.set_scheme("https").ok()?;
        Some(url.into())
    }
    pub fn blocks(&self, page: &str, target: &str, kind: &str, method: &str) -> bool {
        let state = self.state.read().unwrap();
        if state.config.sites.get(&host(page)).is_some_and(|e| e.ads) {
            return false;
        }
        Request::new(target, page, kind, method).is_ok_and(|request| {
            state
                .rules
                .engine
                .check_network_request(&request)
                .should_block()
        })
    }
    pub fn selectors(&self, page: &str, frame: &str) -> Vec<String> {
        if self.exceptions(&host(page)).ads || host(frame).is_empty() {
            return vec![];
        }
        self.state.read().unwrap().rules.selectors(frame)
    }
    pub fn summary(&self, page: &str, blocked: usize) -> String {
        let h = host(page);
        let exceptions = self.exceptions(&h);
        let s = self.state.read().unwrap();
        serde_json::json!({"host":h,"exceptions":exceptions,"lists":s.config.lists,"status":s.status,"blocked":blocked,"local":self.dir.is_some()}).to_string()
    }
    pub fn apply(&self, raw: &str) -> Result<(), String> {
        let change: Change = serde_json::from_str(raw).map_err(|e| e.to_string())?;
        if change
            .lists
            .as_ref()
            .is_some_and(|lists| !valid_sources(lists))
        {
            return Err("Use up to eight HTTPS URLs or absolute file paths".into());
        }
        self.update_config(change.force, |config| {
            if !change.host.is_empty()
                && let Some(exceptions) = change.exceptions
            {
                if exceptions == Exceptions::default() {
                    config.sites.remove(&change.host);
                } else {
                    config.sites.insert(change.host, exceptions);
                }
            }
            if let Some(lists) = change.lists {
                config.lists = lists;
            }
        })
    }

    /// Process-local revision of the selected lists, including private sources.
    pub fn filter_revision(&self) -> u64 {
        self.state.read().unwrap().generation
    }

    /// Export only known public presets. Site exceptions and custom sources stay local.
    pub fn export_filters(&self) -> Result<Vec<u8>, String> {
        let state = self.state.read().unwrap();
        let filters = PortableFilters {
            version: 1,
            lists: PORTABLE_LISTS
                .iter()
                .filter(|source| state.config.lists.iter().any(|list| list == **source))
                .map(|source| (*source).to_owned())
                .collect(),
        };
        serde_json::to_vec(&filters).map_err(|e| e.to_string())
    }

    /// Validate a portable file without changing local settings.
    pub fn validate_filters(bytes: &[u8]) -> Result<(), String> {
        PortableFilters::parse(bytes).map(|_| ())
    }

    /// Replace public presets while retaining local sources and site exceptions.
    pub fn import_filters(&self, bytes: &[u8]) -> Result<(), String> {
        let filters = PortableFilters::parse(bytes)?;
        self.update_config(false, |config| {
            config.lists.retain(|source| !is_portable(source));
            config.lists.extend(filters.lists);
        })
    }

    fn update_config(&self, force: bool, update: impl FnOnce(&mut Config)) -> Result<(), String> {
        self.update_config_with(force, update, |config| {
            let Some(dir) = &self.dir else { return Ok(()) };
            let save = || -> std::io::Result<()> {
                std::fs::create_dir_all(dir)?;
                let tmp = dir.join(format!("privacy.{}.tmp", std::process::id()));
                std::fs::write(&tmp, serde_json::to_vec(config)?)?;
                std::fs::rename(tmp, dir.join("privacy.json"))
            };
            save().map_err(|e| e.to_string())
        })
    }

    fn update_config_with(
        &self,
        force: bool,
        update: impl FnOnce(&mut Config),
        save: impl FnOnce(&Config) -> Result<(), String>,
    ) -> Result<(), String> {
        // Writers must derive their candidate from the last successful save.
        // Request callbacks can continue reading the published state throughout I/O.
        let _writer = self.config_write.lock().unwrap();
        let mut config = self.state.read().unwrap().config.clone();
        update(&mut config);
        if !valid_sources(&config.lists) {
            return Err("Use up to eight HTTPS URLs or absolute file paths".into());
        }
        let changed = config.lists != self.state.read().unwrap().config.lists;
        let builtin = (changed && config.lists.is_empty()).then(|| Rules::build(vec![]));
        save(&config)?;
        let mut state = self.state.write().unwrap();
        let old_config = std::mem::replace(&mut state.config, config);
        let mut retired = None;
        if changed {
            state.generation += 1;
            if let Some(rules) = builtin {
                retired = Some(std::mem::replace(&mut state.rules, rules));
                state.status = "Built-in rules active".into();
            }
        }
        drop(state);
        drop(old_config);
        drop(retired);
        if changed || force {
            self.update.lock().unwrap().force = true;
        }
        Ok(())
    }

    fn publish_rules(&self, generation: u64, rules: Rules, status: String) {
        let mut state = self.state.write().unwrap();
        if state.generation == generation {
            let retired = std::mem::replace(&mut state.rules, rules);
            state.status = status;
            drop(state);
            drop(retired);
        }
    }
    pub fn tick(&'static self) {
        let Some(dir) = &self.dir else { return };
        let mut task = self.update.lock().unwrap();
        if task.busy
            || (!task.force
                && task
                    .last
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(86400)))
        {
            return;
        }
        task.last = Some(Instant::now());
        let force = std::mem::take(&mut task.force);
        let mut state = self.state.write().unwrap();
        let urls = state.config.lists.clone();
        if urls.is_empty() {
            return;
        }
        task.busy = true;
        state.status = "Updating lists…".into();
        let generation = state.generation;
        std::thread::spawn(move || {
            let publish = |extra, status: String| {
                let rules = Rules::build(extra);
                self.publish_rules(generation, rules, status);
            };
            let cached = lists::cached(dir, &urls);
            if !cached.is_empty() {
                publish(cached, "Cached lists active".into());
            }
            match lists::update(dir, &urls, force) {
                Ok(lists) => {
                    let count = lists.len();
                    publish(lists, format!("{count} additional lists active"));
                }
                Err(e) => publish(lists::cached(dir, &urls), e),
            }
            self.update.lock().unwrap().busy = false;
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_save_keeps_requests_live_and_serializes_writers() {
        use std::{sync::mpsc, thread};

        let g = Guard::new(None);
        let (saving_tx, saving_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (read_tx, read_rx) = mpsc::channel();
        thread::scope(|scope| {
            let guard = &g;
            let first = scope.spawn(move || {
                guard.update_config_with(
                    false,
                    |config| {
                        config.sites.entry("first.example".into()).or_default().ads = true;
                    },
                    |_| {
                        saving_tx.send(()).unwrap();
                        release_rx.recv().unwrap();
                        Ok(())
                    },
                )
            });
            saving_rx.recv().unwrap();
            let reader = scope.spawn(move || {
                let blocked = guard.blocks(
                    "https://first.example",
                    "https://ads.doubleclick.net/banner",
                    "script",
                    "GET",
                );
                read_tx.send(blocked).unwrap();
            });
            let second = scope.spawn(move || {
                guard.update_config_with(
                    false,
                    |config| {
                        config.sites.entry("second.example".into()).or_default().ads = true;
                    },
                    |_| Ok(()),
                )
            });
            let read = read_rx.recv_timeout(Duration::from_secs(2));
            release_tx.send(()).unwrap();
            first.join().unwrap().unwrap();
            second.join().unwrap().unwrap();
            reader.join().unwrap();
            assert!(
                read.unwrap(),
                "unpublished exceptions must not affect requests"
            );
        });
        assert!(g.exceptions("first.example").ads);
        assert!(g.exceptions("second.example").ads);
    }

    #[test]
    fn failed_save_and_stale_list_results_leave_active_state_unchanged() {
        let g = Guard::new(None);
        let generation = g.filter_revision();
        let failure = g.update_config_with(
            true,
            |config| {
                config.lists.push(PORTABLE_LISTS[0].into());
                config.sites.entry("example.org".into()).or_default().ads = true;
            },
            |_| Err("disk full".into()),
        );
        assert!(failure.is_err());
        assert_eq!(g.filter_revision(), generation);
        assert!(!g.exceptions("example.org").ads);
        assert!(!g.update.lock().unwrap().force);
        set_filters(&g, &[PORTABLE_LISTS[0]]);
        g.publish_rules(generation, Rules::build(vec![]), "stale".into());
        assert_ne!(g.state.read().unwrap().status, "stale");
    }

    fn set_filters(g: &Guard, sources: &[&str]) {
        g.apply(
            &serde_json::json!({
                "host": "private-sentinel.example",
                "exceptions": {"ads": true, "cookies": true, "http": true},
                "lists": sources,
                "force": false
            })
            .to_string(),
        )
        .unwrap();
    }

    #[test]
    fn portable_filters_exclude_private_data_and_preserve_local_settings() {
        let g = Guard::new(None);
        let private = [
            "/private/sentinel-list.txt",
            "https://example.org/list?token=sentinel-secret",
            "https://sentinel-secret.example/list",
            "https://example.org/sentinel-secret/list",
        ];
        set_filters(
            &g,
            &[
                PORTABLE_LISTS[0],
                private[0],
                private[1],
                private[2],
                private[3],
            ],
        );
        let revision = g.filter_revision();
        let exported = g.export_filters().unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&exported).unwrap(),
            serde_json::json!({"version": 1, "lists": [PORTABLE_LISTS[0]]})
        );
        assert!(!String::from_utf8_lossy(&exported).contains("sentinel"));
        assert!(Guard::validate_filters(&exported).is_ok());

        let imported = serde_json::to_vec(&serde_json::json!({
            "version": 1, "lists": [PORTABLE_LISTS[1]]
        }))
        .unwrap();
        g.import_filters(&imported).unwrap();
        assert!(g.filter_revision() > revision);
        let state = g.state.read().unwrap();
        assert!(state.config.sites["private-sentinel.example"].ads);
        for source in private {
            assert!(state.config.lists.iter().any(|list| list == source));
        }
        assert!(
            !state
                .config
                .lists
                .iter()
                .any(|list| list == PORTABLE_LISTS[0])
        );
        drop(state);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&g.export_filters().unwrap()).unwrap(),
            serde_json::from_slice::<serde_json::Value>(&imported).unwrap()
        );
    }

    #[test]
    fn invalid_portable_filters_do_not_mutate_settings() {
        let g = Guard::new(None);
        set_filters(&g, &[PORTABLE_LISTS[0], "/private/sentinel"]);
        let before = g.export_filters().unwrap();
        let revision = g.filter_revision();
        let invalid = [
            r#"{"version":2,"lists":[]}"#.to_owned(),
            r#"{"version":1,"lists":["/private/sentinel"]}"#.to_owned(),
            r#"{"version":1,"lists":["https://example.org/list?token=sentinel"]}"#.to_owned(),
            r#"{"version":1,"lists":[],"token":"sentinel"}"#.to_owned(),
            serde_json::json!({"version": 1, "lists": [PORTABLE_LISTS[0], PORTABLE_LISTS[0]]})
                .to_string(),
            " ".repeat(MAX_PORTABLE_BYTES + 1),
        ];
        for raw in invalid {
            assert!(Guard::validate_filters(raw.as_bytes()).is_err());
            assert!(g.import_filters(raw.as_bytes()).is_err());
            assert_eq!(g.export_filters().unwrap(), before);
            assert_eq!(g.filter_revision(), revision);
        }
    }

    #[test]
    fn import_does_not_discard_private_sources_to_fit_limit() {
        let g = Guard::new(None);
        let sources: Vec<String> = (0..8).map(|i| format!("/private/source-{i}")).collect();
        let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
        set_filters(&g, &sources);
        let revision = g.filter_revision();
        let bytes =
            serde_json::to_vec(&serde_json::json!({"version": 1, "lists": [PORTABLE_LISTS[0]]}))
                .unwrap();
        assert!(Guard::validate_filters(&bytes).is_ok());
        assert!(g.import_filters(&bytes).is_err());
        assert_eq!(g.filter_revision(), revision);
        assert_eq!(g.state.read().unwrap().config.lists.len(), 8);
    }

    #[test]
    fn site_and_list_edits_preserve_each_others_settings() {
        let g = Guard::new(None);
        g.apply(r#"{"lists":["https://easylist.to/easylist/easylist.txt"],"force":false}"#)
            .unwrap();
        g.apply(r#"{"host":"example.org","exceptions":{"ads":true,"cookies":false,"http":false}}"#)
            .unwrap();
        assert_eq!(g.state.read().unwrap().config.lists, [PORTABLE_LISTS[0]]);
        g.apply(r#"{"lists":[],"force":true}"#).unwrap();
        assert!(g.exceptions("example.org").ads);
        g.apply(
            r#"{"host":"example.org","exceptions":{"ads":false,"cookies":false,"http":false}}"#,
        )
        .unwrap();
        assert_eq!(g.exceptions("example.org"), Exceptions::default());
        assert!(g.state.read().unwrap().config.lists.is_empty());
    }

    #[test]
    fn scoped_exceptions() {
        let g = Guard::new(None);
        let page = "https://news.example.org/";
        let ad = "https://ads.doubleclick.net/banner";
        assert!(g.blocks(page, ad, "script", "GET"));
        assert!(!g.blocks(page, "https://news.example.org/story.js", "script", "GET"));
        assert!(g.allow_cookie(page, "https://cdn.example.org"));
        assert!(!g.allow_cookie(page, ad));
        assert!(!g.allow_cookie("https://a.example.co.uk", "https://b.other.co.uk"));
        assert!(!g.allow_cookie("https://alice.github.io", "https://bob.github.io"));
        assert!(g.selectors(page, page).iter().any(|s| s == ".ad-banner"));
        g.apply(r#"{"host":"news.example.org","exceptions":{"ads":true,"cookies":true,"http":true},"lists":[],"force":false}"#).unwrap();
        assert!(g.allow_cookie(page, ad));
        assert!(!g.blocks(page, ad, "script", "GET"));
        assert!(g.selectors(page, page).is_empty());
        assert!(g.upgrade("http://news.example.org").is_none());
        assert!(g.blocks("https://example.org", ad, "script", "GET"));
    }
    #[test]
    fn upgrade_preserves_path_and_local_services() {
        let g = Guard::new(None);
        assert_eq!(
            g.upgrade("http://example.org/a?q=1#b").as_deref(),
            Some("https://example.org/a?q=1#b")
        );
        for v in [
            "http://localhost",
            "http://127.0.0.1/test",
            "http://[::1]/",
            "http://server.local",
            "https://example.org",
            "http://example.org:8080",
        ] {
            assert!(g.upgrade(v).is_none());
        }
    }
}
