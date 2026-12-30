use browser_engine::{Action, Engine, Navigation};
use rune::{AppSpec, Cx, El, Tx, el, text, tok};
use std::time::Duration;
use url::Url;
use workspace::Workspace;

// Legacy manual groups remain dormant. Automatic topics have independent membership.
const TAB_GROUPS: bool = false;
const BAR: f32 = 52.;
const HOME: &str = "about:blank";

fn destination(input: &str) -> Result<String, &'static str> {
    let value = input.trim();
    if value.is_empty() || value == HOME {
        return Ok(HOME.into());
    }
    if value
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
    {
        return browser_engine::local_file_url(value)
            .ok_or("Use a local file URL such as file:///Users/me/page.html");
    }
    let host = value.split(['/', '?', '#']).next().unwrap_or_default();
    let local = host
        .split(':')
        .next()
        .is_some_and(|h| h.eq_ignore_ascii_case("localhost") || h == "127.0.0.1")
        || host.starts_with("[::1]");
    let port = host
        .rsplit_once(':')
        .is_some_and(|(_, p)| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let explicit = value.contains("://");
    if !explicit && !port && !host.starts_with('[') && host.contains(':') && !host.contains(' ') {
        return Err("Use HTTP, HTTPS or a local file URL");
    }
    let url = if explicit {
        Url::parse(value)
    } else if !host.contains(char::is_whitespace)
        && (local || host.contains('.') || port || host.starts_with('['))
    {
        let scheme = if local { "http" } else { "https" };
        Url::parse(&format!("{scheme}://{value}"))
    } else {
        return Ok(
            Url::parse_with_params("https://www.google.com/search", [("q", value)])
                .unwrap()
                .into(),
        );
    }
    .map_err(|_| "Check the address and try again")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Use a local file URL or a web address without credentials");
    }
    Ok(url.into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaneKind {
    Browser,
    Inspector,
    Terminal,
    Agent,
    Metal,
}

struct Window {
    engine: Engine,
    ws: Workspace,
    nav: Navigation,
    editing: bool,
    initial: Option<String>,
    documents: std::collections::VecDeque<String>,
    #[cfg(debug_assertions)]
    check_power: bool,
    check_url: Option<String>,
    check: Option<workspace::Check>,
    last_tick: std::time::Instant,
}

impl Window {
    fn next_link(&mut self) -> Option<String> {
        self.engine
            .external_link()
            .or_else(|| self.documents.pop_front())
    }

    fn stop(&mut self) {
        self.local_tick(self.ws.prefs.startup.restore, true);
        self.flush_session();
        self.engine.stop();
    }
    fn perform(&mut self, action: Action, tx: &mut Tx) {
        match action {
            Action::DevTools => self.inspect(tx),
            Action::Address | Action::Back | Action::Forward | Action::Reload | Action::Stop
                if self.focused_kind() != PaneKind::Browser => {}
            Action::Address => {
                let value = if self.nav.url == HOME {
                    ""
                } else {
                    &self.nav.url
                };
                self.edit(value, true);
                self.editing = true;
            }
            Action::Back | Action::Forward | Action::Reload | Action::Stop | Action::Page => {
                self.engine.hide_address();
                self.editing = false;
                tx.blur();
                self.engine.action(self.ws.id(), action);
            }
            _ => self.engine.action(self.ws.id(), action),
        }
    }

    fn edit(&self, value: &str, toolbar: bool) {
        self.engine.action(self.ws.id(), Action::Address);
        self.engine.show_address(value, toolbar);
    }

    fn submit(&mut self, value: &str, tx: &mut Tx) {
        if matches!(value.trim(), "chrome://extensions" | "chrome://extensions/") {
            self.engine.hide_address();
            self.editing = false;
            tx.blur();
            self.engine
                .open_extensions(browser_engine::ExtensionPage::Manager);
            return;
        }
        match destination(value) {
            Err(e) => {
                if !self.editing {
                    self.edit(value, true);
                    self.editing = true;
                }
                self.engine.address_error(e);
            }
            Ok(url) => {
                self.engine.hide_address();
                self.editing = false;
                tx.blur();
                if !self.engine.open_store_address(&url) {
                    self.engine.navigate(self.ws.id(), &url);
                    self.engine.action(self.ws.id(), Action::Page);
                }
            }
        }
    }
}

// CEF recommends pumping at least every 33 ms even without a scheduling
// callback. Keep the shorter interval while interactive work is in flight.
fn poll_delay(interactive: bool) -> Duration {
    Duration::from_millis(if interactive { 8 } else { 32 })
}

fn poll(s: &mut Window, _: f64, tx: &mut Tx) -> bool {
    s.engine.pump();
    let mut dirty = s.preferences(tx);
    dirty |= s.update_pages(tx);
    if s.initial.is_none()
        && let Some(url) = s.next_link()
    {
        s.create_tab(&url, None, String::new(), tx);
        dirty = true;
    }
    dirty |= s.update_agents(tx);
    if s.last_tick.elapsed() >= Duration::from_millis(300) {
        s.lifecycle(std::time::Instant::now());
        dirty |= s.ws.update_topics(std::time::Instant::now());
        s.local_tick(s.ws.prefs.startup.restore, false);
        s.last_tick = std::time::Instant::now();
    }
    #[cfg(debug_assertions)]
    if s.check_power {
        dirty |= s.check_power(tx);
    }
    if let Some(mut check) = s.check.take() {
        dirty |= check.run(s, tx);
        s.check = Some(check);
    } else if s.check_url.as_ref() == Some(&s.nav.url) && !s.nav.loading {
        let title = s.engine.page_title(s.ws.id());
        if title.starts_with("Roam scroll ") || title == "Roam local fixture" {
            println!("{title}");
            tx.quit();
        }
    }
    let mut session_changed = dirty;
    while let Some(input) = s.engine.input() {
        if s.check.is_none() || matches!(input.code, 30 | 75 | 76 | 127..=131) {
            // Motion and scrolling only update presentation. Mouse-up commits
            // the final order or geometry, even for a batch of pointer events.
            let transient = matches!(input.code, 83 | 87);
            let changed = s.input(input, tx);
            session_changed |= changed && !transient;
            dirty |= changed;
        }
    }
    // Schedule after input so mouse-down starts display-link pacing immediately.
    // Bound the fast path even if a native control consumes mouse-up.
    if s.ws.tracking() && s.engine.primary_button_down() {
        tx.wake_after(Duration::ZERO);
    } else {
        tx.wake_after(poll_delay(
            s.initial.is_some()
                || s.editing
                || s.check.is_some()
                || s.nav.loading
                || s.engine.agent_count() > 0,
        ));
    }
    s.ws.mark_session_changed(session_changed);
    s.poll_completion();
    dirty
}

fn ease(seconds: f32) -> rune::Curve {
    rune::Curve::tween(seconds, rune::Easing::EASE_OUT)
}
macro_rules! glyph {
 ($name:ident,$path:literal) => {
 static $name:rune::Icon = rune::Icon{name:stringify!($name),view:20.,body:concat!(r#"<path d=""#,$path,r#"" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#)};
 };
}
mod chrome;
mod preferences;
mod workspace;
glyph!(FORWARD, "M7 4l6 6-6 6");
glyph!(TOOLS, "M7 5l-5 5 5 5m6-10 5 5-5 5");

fn view(s: &Window, cx: &mut Cx<Window>) -> El {
    let d = s.duration();
    let (w, h) = cx.window_size();
    let t = s.ws.prefs.theme();
    let error = s.nav.error.as_deref();
    let top = s.ws.chrome_height() + if error.is_some() { 34. } else { 0. };
    let home = s.focused_kind() == PaneKind::Browser
        && (s.nav.url == HOME || s.nav.url.is_empty())
        && error.is_none();

    let mut root = el().w_full().h_full().fill(t.bg);
    if let Some(reason) = error {
        root = root.child(
            text(reason)
                .key("error")
                .role("alert")
                .label(reason.to_owned())
                .transition(rune::Transition::opacity())
                .transition_motion(ease(d), ease(d * 0.5))
                .color(tok::accent(3, true))
                .absolute(20., s.ws.chrome_height() + 3.),
        );
    }
    let start = home
        && s.uses_start_page()
        && !s
            .initial
            .as_ref()
            .is_some_and(|first| !first.is_empty() || s.ws.restoring_web_page());
    if start {
        root = root.child(s.ws.start_page(w, h, d));
    }
    let root = s.tiles(root, w, h, top, d);
    s.engine.landscape(start, s.ws.prefs.dark, d > 0.);
    s.toolbar(w);
    root
}

pub fn run() {
    if let Ok(exe) = std::env::current_exe()
        && let Some(contents) = exe.parent().and_then(std::path::Path::parent)
    {
        preferences::register_fonts(&contents.join("Resources/Fonts"));
    }
    let (ws, engine) = Workspace::start();
    let runtime = engine.runtime();
    rune::orderly_exit();
    let s = Window {
        engine,
        ws,
        last_tick: std::time::Instant::now(),
        nav: Navigation::default(),
        editing: false,
        check: workspace::Check::new(),
        #[cfg(debug_assertions)]
        check_power: std::env::var_os("ROAM_CHECK_POWER").is_some()
            && std::env::var_os("ROAM_DATA_DIR").is_some()
            && std::env::var_os("ROAM_CHECK_M5_URL").is_some(),
        check_url: std::env::var("ROAM_CHECK_URL")
            .or_else(|_| std::env::var("ROAM_CHECK_M5_URL"))
            .ok(),
        documents: Default::default(),
        initial: Some(
            std::env::args()
                .skip(1)
                .find(|arg| arg != "--private")
                .filter(|s| !s.starts_with('-'))
                .unwrap_or_default(),
        ),
    };
    AppSpec {
        poll: Some(poll),
        min_size: Some((
            if browser_engine::private_window() {
                610.
            } else {
                540.
            },
            320.,
        )),
        ..AppSpec::new("Roam", (1180., 780.), || unreachable!(), view)
    }
    .with_state(s)
    .chrome(rune::Chrome {
        traffic_lights: Some((19., (BAR - rune::Chrome::TRAFFIC_LIGHT) / 2.)),
        ..rune::Chrome::DEFAULT
    })
    .on_open_files(|s, paths, _| {
        if browser_engine::private_window()
            || std::env::args_os()
                .nth(1)
                .is_some_and(|arg| arg == "--open-group")
        {
            return;
        }
        // Drain through the usual startup and tab-opening path after layout.
        let available = 64 - s.documents.len();
        s.documents.extend(
            paths
                .iter()
                .filter_map(|path| {
                    let url = Url::from_file_path(path).ok()?;
                    browser_engine::local_file_url(url.as_str())
                })
                .take(available),
        );
    })
    .on_close(|s, _| s.stop())
    .on_quit(|s, _| s.stop())
    .run();
    drop(runtime);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polling_keeps_idle_pumps_within_cef_guidance() {
        assert_eq!(poll_delay(true), Duration::from_millis(8));
        assert!(poll_delay(false) <= Duration::from_millis(33));
        assert!(poll_delay(false) > poll_delay(true));
    }

    #[test]
    fn addresses() {
        assert_eq!(
            destination(" example.org/path ").unwrap(),
            "https://example.org/path"
        );
        assert_eq!(
            destination("localhost:3000").unwrap(),
            "http://localhost:3000/"
        );
        assert_eq!(destination("[::1]:8080").unwrap(), "http://[::1]:8080/");
        assert_eq!(
            destination("https://例え.テスト").unwrap(),
            "https://xn--r8jz45g.xn--zckzah/"
        );
    }
    #[test]
    fn local_file_addresses() {
        let link = "file:///Users/me/Documents/outputs/Carnage.html";
        assert_eq!(destination(link).unwrap(), link);
        assert_eq!(
            destination(" FILE://localhost/tmp/My page%23.html?q=1#intro ").unwrap(),
            "file:///tmp/My%20page%23.html?q=1#intro"
        );
    }

    #[test]
    fn search_and_invalid_input() {
        assert_eq!(
            destination("Rust & CEF").unwrap(),
            "https://www.google.com/search?q=Rust+%26+CEF"
        );
        for bad in [
            "javascript:alert(1)",
            "file://server/share/page.html",
            "file:relative.html",
            "file:////server/share",
            "file:///tmp/a%00.html",
            "https://user:pw@example.org",
            "http://",
        ] {
            assert!(destination(bad).is_err(), "{bad}");
        }
    }
}
