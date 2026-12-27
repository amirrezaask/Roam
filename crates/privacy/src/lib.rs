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
#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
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
#[derive(Deserialize)]
struct Change {
    host: String,
    exceptions: Exceptions,
    lists: Vec<String>,
    force: bool,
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
        if !valid_sources(&change.lists) {
            return Err("Use up to eight HTTPS URLs or absolute file paths".into());
        }
        let mut config = self.state.read().unwrap().config.clone();
        if !change.host.is_empty() {
            if change.exceptions == Exceptions::default() {
                config.sites.remove(&change.host);
            } else {
                config.sites.insert(change.host, change.exceptions);
            }
        }
        let changed = config.lists != change.lists;
        config.lists = change.lists;
        if let Some(dir) = &self.dir {
            let save = || -> std::io::Result<()> {
                std::fs::create_dir_all(dir)?;
                let tmp = dir.join(format!("privacy.{}.tmp", std::process::id()));
                std::fs::write(&tmp, serde_json::to_vec(&config)?)?;
                std::fs::rename(tmp, dir.join("privacy.json"))
            };
            save().map_err(|e| e.to_string())?;
        }
        let mut state = self.state.write().unwrap();
        state.config = config;
        if changed {
            state.generation += 1;
            if state.config.lists.is_empty() {
                state.rules = Rules::build(vec![]);
                state.status = "Built-in rules active".into();
            }
        }
        drop(state);
        if changed || change.force {
            self.update.lock().unwrap().force = true;
        }
        Ok(())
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
                let mut s = self.state.write().unwrap();
                if s.generation == generation {
                    s.rules = rules;
                    s.status = status;
                }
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
