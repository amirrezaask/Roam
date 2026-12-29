use browser_engine::{Action, Engine, Navigation};
use rune::{AppSpec, Cx, El, Tx, el, text, tok};
use std::time::Duration;
use url::Url;
use workspace::Workspace;

// Keep saved membership and session formats intact while group UI is paused.
const TAB_GROUPS: bool = false;
const BAR: f32 = 52.;
const HOME: &str = "about:blank";

fn destination(input: &str) -> Result<String, &'static str> {
    let value = input.trim();
    if value.is_empty() || value == HOME {
        return Ok(HOME.into());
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
        return Err("Only HTTP and HTTPS addresses are supported");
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
        return Err("Use an HTTP or HTTPS address without credentials");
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
    check_url: Option<String>,
    check: Option<workspace::Check>,
    last_tick: std::time::Instant,
}

impl Window {
    fn stop(&mut self) {
        self.local_tick(self.ws.prefs.startup.restore, true);
        self.engine.stop();
    }
    fn perform(&mut self, action: Action, tx: &mut Tx) {
        match action {
            Action::DevTools => self.inspect(tx),
            Action::Address | Action::Back | Action::Forward | Action::Reload | Action::Stop
                if self.focused_kind() != PaneKind::Browser => {}
            Action::Address => {
                // Warm the read-only history index while the editor opens.
                self.request_completion("");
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
                self.engine.navigate(self.ws.id(), &url);
                self.engine.action(self.ws.id(), Action::Page);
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
    tx.wake_after(poll_delay(
        s.editing || s.check.is_some() || s.nav.loading || s.engine.agent_count() > 0,
    ));
    s.engine.pump();
    let mut dirty = s.preferences();
    dirty |= s.update_pages(tx);
    dirty |= s.update_agents(tx);
    if s.last_tick.elapsed() >= Duration::from_millis(300) {
        s.lifecycle(std::time::Instant::now());
        s.local_tick(s.ws.prefs.startup.restore, false);
        s.last_tick = std::time::Instant::now();
    }
    if let Some(mut check) = s.check.take() {
        dirty |= check.run(s, tx);
        s.check = Some(check);
    } else if s.check_url.as_ref() == Some(&s.nav.url) && !s.nav.loading {
        let title = s.engine.title(0);
        if title.starts_with("Ply scroll ") || title == "Ply local fixture" {
            println!("{title}");
            tx.quit();
        }
    }
    while let Some(input) = s.engine.input() {
        if s.check.is_none() || matches!(input.code, 30 | 73 | 75 | 76 | 127..=131) {
            dirty |= s.input(input, tx);
        }
    }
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
    let top = BAR + if error.is_some() { 34. } else { 0. };
    let home = s.focused_kind() == PaneKind::Browser
        && (s.nav.url == HOME || s.nav.url.is_empty())
        && error.is_none();

    let mut root = el().w_full().h_full().fill(t.bg);
    if s.nav.loading {
        let progress = f32::from(s.nav.progress) / 100.;
        root = root.child(
            el().key("page-progress")
                .absolute(0., BAR - 2.)
                .size(w * progress, 2.)
                .radius(1.)
                .fill(s.ws.prefs.accent())
                .frame_motion(ease(d * 0.7))
                .transition(rune::Transition::opacity())
                .transition_motion(ease(d * 0.35), ease(d * 0.65)),
        );
    }
    if let Some(reason) = error {
        root = root.child(
            text(reason)
                .key("error")
                .role("alert")
                .label(reason.to_owned())
                .transition(rune::Transition::opacity())
                .transition_motion(ease(d), ease(d * 0.5))
                .color(tok::accent(3, true))
                .absolute(20., BAR + 3.),
        );
    }
    if home && s.single() {
        let (left, width) = s.ws.home_rect(w);
        root = root.child(
            el().key("home")
                .transition(rune::Transition::scale(0.965).combined(rune::Transition::opacity()))
                .transition_motion(ease(d), ease(d * 0.5))
                .size(width, h - BAR)
                .absolute(left, BAR)
                .frame_motion(ease(d))
                .center()
                .child(
                    rune::col()
                        .center()
                        .gap(14.)
                        .child(
                            text("Ply")
                                .font(rune::TextStyle::new(54., 600.))
                                .color(t.text),
                        )
                        .child(
                            text(s.ws.prefs.hint("Search or enter an address", 1))
                                .color(t.text_secondary),
                        )
                        .child(
                            text(if browser_engine::private_window() {
                                "Private window"
                            } else if s.ws.prefs.startup.restore {
                                "Restore tabs on launch"
                            } else {
                                "Fresh start"
                            })
                            .font(rune::TextStyle::new(12., 400.))
                            .color(t.text_secondary),
                        ),
                ),
        );
    }
    let root = s.tiles(root, w, h, top, d);
    s.toolbar(w);
    root
}

pub fn run() {
    let ws = Workspace::new();
    let engine = Engine::browser(ws.prefs.startup.remember);
    let runtime = engine.runtime();
    rune::orderly_exit();
    let s = Window {
        engine,
        ws,
        last_tick: std::time::Instant::now(),
        nav: Navigation::default(),
        editing: false,
        check: workspace::Check::new(),
        check_url: std::env::var("PLY_CHECK_URL")
            .or_else(|_| std::env::var("PLY_CHECK_M5_URL"))
            .ok(),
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
        ..AppSpec::new("Ply", (1180., 780.), || unreachable!(), view)
    }
    .with_state(s)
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
    fn search_and_invalid_input() {
        assert_eq!(
            destination("Rust & CEF").unwrap(),
            "https://www.google.com/search?q=Rust+%26+CEF"
        );
        for bad in [
            "javascript:alert(1)",
            "file:///tmp/test",
            "https://user:pw@example.org",
            "http://",
        ] {
            assert!(destination(bad).is_err());
        }
    }
}
