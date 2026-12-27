use browser_engine::{Action, Engine, Navigation};
use rune::{AppSpec, Cx, El, Tx, el, text, tok};
use std::time::Duration;
use url::Url;
use workspace::Workspace;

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
                let value = if self.nav.url == HOME {
                    ""
                } else {
                    &self.nav.url
                };
                self.edit(value);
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

    fn edit(&self, value: &str) {
        self.engine.action(self.ws.id(), Action::Address);
        self.engine.show_address(value);
    }

    fn submit(&mut self, value: &str, tx: &mut Tx) {
        match destination(value) {
            Err(e) => {
                if !self.editing {
                    self.edit(value);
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

fn poll(s: &mut Window, _: f64, tx: &mut Tx) -> bool {
    tx.wake_after(Duration::from_millis(8));
    s.engine.pump();
    let mut dirty = s.preferences();
    dirty |= s.update_pages(tx);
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
        if s.check.is_none() || input.code == 30 {
            dirty |= s.input(input, tx);
        }
    }
    dirty
}

fn ease(seconds: f32) -> rune::Curve {
    rune::Curve::tween(seconds, rune::Easing::EASE_OUT)
}
fn interactive(button: El, d: f32) -> El {
    if d == 0. {
        return button;
    }
    button
        .press_scale(0.90)
        .press_motion(ease(d * 0.32), ease(d * 0.7))
        .hover_motion(ease(d * 0.45), ease(d * 0.65))
        .transition(rune::Transition::scale(0.9).combined(rune::Transition::opacity()))
        .transition_motion(ease(d * 0.65), ease(d * 0.45))
}

macro_rules! glyph {
 ($name:ident,$path:literal) => {
 static $name:rune::Icon = rune::Icon{name:stringify!($name),view:20.,body:concat!(r#"<path d=""#,$path,r#"" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#)};
 };
}
mod preferences;
mod workspace;
glyph!(
    SIDEBAR,
    "M4 3h12q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V5q0-2 2-2M8 3v14"
);
glyph!(BACK, "M13 4l-6 6 6 6");
glyph!(FORWARD, "M7 4l6 6-6 6");
glyph!(RELOAD, "M16 8a6.6 6.6 0 1 0 0 5M16 3v5h-5");
glyph!(STOP, "M5 5l10 10M5 15 15 5");
glyph!(SEARCH, "M9 15a6 6 0 1 0 0-12 6 6 0 1 0 0 12m4.5-1.5L18 18");
glyph!(TOOLS, "M7 5l-5 5 5 5m6-10 5 5-5 5");
glyph!(
    OVERVIEW,
    "M3 3h5v5H3zM12 3h5v5h-5zM3 12h5v5H3zM12 12h5v5h-5z"
);
glyph!(
    RIGHT,
    "M4 3h12q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V5q0-2 2-2M10 3v14"
);
glyph!(
    DOWN,
    "M4 3h12q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V5q0-2 2-2M2 10h16"
);
fn control(
    s: &Window,
    d: f32,
    label: &'static str,
    icon: &'static rune::Icon,
    x: f32,
    action: Action,
    enabled: bool,
) -> El {
    let t = s.ws.prefs.theme();
    let button = interactive(
        el().key(label)
            .label(label)
            .role("button")
            .help(s.ws.prefs.hint(
                label,
                match action {
                    Action::Address => 1,
                    Action::Back => 2,
                    Action::Forward => 3,
                    Action::Reload => 4,
                    Action::DevTools => 5,
                    _ => 0,
                },
            ))
            .absolute(x, 10.)
            .size(32., 32.)
            .radius(8.)
            .center()
            .child(rune::icon(icon, 18.).color(if enabled {
                t.text.alpha(0.78)
            } else {
                t.text.alpha(0.23)
            })),
        d,
    );
    if enabled {
        button
            .hover_fill(t.control_off)
            .on_press(move |s: &mut Window, tx: &mut Tx| s.perform(action, tx))
    } else {
        button
    }
}

static UNZOOM: rune::Icon = rune::Icon {
    name: "unzoom-pane",
    view: 20.,
    body: r#"<path d="M3 3l5 5M3 8h5V3m9 14-5-5m5 0h-5v5" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
glyph!(
    DOWNLOAD,
    "M10 2V13M5 8L10 13L15 8M3 13V16Q3 18 5 18H15Q17 18 17 16V13"
);
glyph!(
    SHIELD,
    "M10 2 L17 5 V9 Q17 15 10 18 Q3 15 3 9 V5 Z M7 10 L9 12 L13 8"
);
const UNZOOM_WIDTH: f32 = 32.;
// Keep window controls stable. Every new pane kind chooses its own actions here.
fn pane_toolbar(s: &Window, root: El, w: f32, d: f32) -> El {
    let t = s.ws.prefs.theme();
    match s.focused_kind() {
        PaneKind::Inspector => root.child(control(
            s,
            d,
            "Close Developer Tools",
            &STOP,
            w - 152.,
            Action::DevTools,
            true,
        )),
        PaneKind::Browser => root
            .child(
                el().absolute(128., 17.)
                    .size(1., 18.)
                    .fill(t.text.alpha(0.13)),
            )
            .child(control(s, d, "Back", &BACK, 138., Action::Back, s.nav.back))
            .child(control(
                s,
                d,
                "Forward",
                &FORWARD,
                168.,
                Action::Forward,
                s.nav.forward,
            ))
            .child(if s.nav.loading {
                control(s, d, "Stop", &STOP, 200., Action::Stop, true)
            } else {
                control(s, d, "Reload", &RELOAD, 200., Action::Reload, true)
            })
            .child(control(
                s,
                d,
                "Search or enter an address",
                &SEARCH,
                234.,
                Action::Address,
                true,
            ))
            .child(control(
                s,
                d,
                "Developer tools",
                &TOOLS,
                w - 152.,
                Action::DevTools,
                true,
            )),
    }
}

fn view(s: &Window, cx: &mut Cx<Window>) -> El {
    let d = s.duration();
    let (w, h) = cx.window_size();
    let t = s.ws.prefs.theme();
    let error = s.nav.error.as_deref();
    let top = BAR + if error.is_some() { 34. } else { 0. };
    let home = s.focused_kind() == PaneKind::Browser
        && (s.nav.url == HOME || s.nav.url.is_empty())
        && error.is_none();

    let mut root = pane_toolbar(s, el().w_full().h_full().fill(t.bg), w, d);
    if browser_engine::private_window() {
        root = root.child(
            el().absolute(305., 14.)
                .size(65., 24.)
                .radius(12.)
                .fill(rune::Color::srgb(0x714cca))
                .center()
                .child(
                    text("Private")
                        .font(rune::TextStyle::new(12., 600.))
                        .color(rune::Color::srgb(0xffffff)),
                ),
        );
    }
    if s.zoomed() {
        root = root.child(
            interactive(
                el().key("unzoom")
                    .label("Unzoom pane")
                    .role("button")
                    .help(s.ws.prefs.hint("Unzoom pane", 16))
                    .absolute(w - 228., 10.)
                    .size(UNZOOM_WIDTH, 32.)
                    .radius(8.)
                    .fill(t.control_off)
                    .hover_fill(t.text.alpha(0.18))
                    .center()
                    .child(rune::icon(&UNZOOM, 18.).color(t.text)),
                d,
            )
            .on_press(Window::unzoom),
        );
    }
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
    for (label, icon, code, x) in [
        ("Privacy", &SHIELD, 65, 268.),
        ("Tabs", &SIDEBAR, 28, 86.),
        ("Split right", &RIGHT, 13, w - 78.),
        ("Split down", &DOWN, 14, w - 44.),
        ("Overview", &OVERVIEW, 18, w - 112.),
        ("Downloads", &DOWNLOAD, 61, w - 188.),
    ] {
        if code == 65 && s.focused_kind() != PaneKind::Browser {
            continue;
        }
        root = root.child(
            interactive(
                el().key(label)
                    .label(label)
                    .role("button")
                    .help(s.ws.prefs.hint(label, code))
                    .absolute(x, 10.)
                    .size(32., 32.)
                    .radius(8.)
                    .center()
                    .hover_fill(t.control_off),
                d,
            )
            .child(rune::icon(icon, 18.).color(t.text.alpha(0.78)))
            .on_press(move |s: &mut Window, tx: &mut Tx| s.command(code, tx)),
        );
    }
    s.tiles(root, w, h, top, d)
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
