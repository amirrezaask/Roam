mod workspace;
use browser_engine::{Action, Engine, Navigation};
use rune::{AppSpec, Cx, El, Key, KeyEvent, TextEdit, Tx, el, text, text_input, tok};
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

struct Window {
    engine: Engine,
    ws: Workspace,
    nav: Navigation,
    field: TextEdit,
    editing: bool,
    initial: Option<String>,
    check_url: Option<String>,
    check: Option<workspace::Check>,
    invalid: Option<&'static str>,
}

impl Window {
    fn restore(&mut self) {
        self.invalid = None;
        self.field = TextEdit::new(if self.nav.url == HOME {
            ""
        } else {
            &self.nav.url
        });
    }

    fn perform(&mut self, action: Action, tx: &mut Tx) {
        match action {
            Action::Address => {
                self.engine.action(self.ws.id(), action);
                self.editing = true;
                tx.focus("address", false);
                tx.select_all_text("address");
            }
            Action::Back | Action::Forward | Action::Reload | Action::Stop | Action::Page => {
                if self.editing {
                    self.restore();
                }
                self.editing = false;
                tx.blur();
                self.engine.action(self.ws.id(), action);
            }
            _ => self.engine.action(self.ws.id(), action),
        }
    }

    fn submit(&mut self, tx: &mut Tx) {
        match destination(&self.field.text) {
            Err(e) => self.invalid = Some(e),
            Ok(url) => {
                self.invalid = None;
                self.editing = false;
                tx.blur();
                self.field = TextEdit::new(if url == HOME { "" } else { &url });
                self.engine.navigate(self.ws.id(), &url);
                self.engine.action(self.ws.id(), Action::Page);
            }
        }
    }
}

fn poll(s: &mut Window, _: f64, tx: &mut Tx) -> bool {
    tx.wake_after(Duration::from_millis(8));
    s.engine.pump();
    let mut dirty = s.update_pages(tx);
    if let Some(mut check) = s.check.take() {
        dirty |= check.run(s, tx);
        s.check = Some(check);
    } else if s.check_url.as_ref() == Some(&s.nav.url) && !s.nav.loading {
        let title = s.engine.title(0);
        if title.starts_with("Ply scroll ") {
            println!("{title}");
            tx.quit();
        }
    }
    while let Some(input) = s.engine.input() {
        if s.check.is_none() {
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

fn control(
    d: f32,
    label: &'static str,
    icon: &'static str,
    x: f32,
    action: Action,
    enabled: bool,
) -> El {
    let t = tok::theme(true);
    let button = interactive(
        el().key(label)
            .label(label)
            .role("button")
            .help(label)
            .absolute(x, 10.)
            .size(32., 32.)
            .radius(8.)
            .center()
            .child(text(icon).font(tok::type_::TITLE).color(if enabled {
                t.text
            } else {
                t.indicator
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
const UNZOOM_WIDTH: f32 = 32.;
fn address_width(w: f32, zoomed: bool) -> f32 {
    w - 400. - if zoomed { UNZOOM_WIDTH + 8. } else { 0. }
}

fn view(s: &Window, cx: &mut Cx<Window>) -> El {
    let d = s.duration();
    let (w, h) = cx.window_size();
    let t = tok::theme(true);
    let error = s.invalid.or(s.nav.error.as_deref());
    let top = BAR + if error.is_some() { 34. } else { 0. };
    let home = (s.nav.url == HOME || s.nav.url.is_empty()) && error.is_none();

    let field_width = address_width(w, s.zoomed());
    let field = text_input(&s.field, tok::type_::BODY)
        .key("address")
        .border(
            1.,
            if s.editing {
                tok::accent(0, true)
            } else {
                rune::Color::TRANSPARENT
            },
        )
        .motion(if d > 0. {
            rune::Spring::new(d, 0.)
        } else {
            rune::Spring::NONE
        })
        .label("Address or search")
        .single_line()
        .select_all_on_focus(true)
        .absolute(202., 9.)
        .size(field_width, 34.)
        .radius(10.)
        .padding(8.)
        .fill(t.control_off)
        .color(t.text)
        .placeholder("Search Google or enter a URL", t.text_secondary)
        .on_edit(|s: &mut Window| &mut s.field)
        .on_focus_change(|s: &mut Window, focused, _| s.editing = focused)
        .on_input_change(|s: &mut Window, _| s.invalid = None)
        .on_input_key(|s: &mut Window, k: &KeyEvent, tx: &mut Tx| {
            if k.key == Key::Escape {
                s.perform(Action::Page, tx);
                true
            } else {
                false
            }
        })
        .on_submit(Window::submit);
    let mut root = el()
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(control(d, "Back  ⌘[", "‹", 88., Action::Back, s.nav.back))
        .child(control(
            d,
            "Forward  ⌘]",
            "›",
            122.,
            Action::Forward,
            s.nav.forward,
        ))
        .child(if s.nav.loading {
            control(d, "Stop", "×", 156., Action::Stop, true)
        } else {
            control(d, "Reload  ⌘R", "↻", 156., Action::Reload, true)
        })
        .child(field)
        .child(control(
            d,
            "Developer tools  ⌥⌘I",
            "‹›",
            w - 46.,
            Action::DevTools,
            true,
        ));
    if s.zoomed() {
        root = root.child(
            interactive(
                el().key("unzoom")
                    .label("Unzoom pane")
                    .role("button")
                    .help("Unzoom pane  ⇧⌘Return")
                    .absolute(202. + field_width + 8., 10.)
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
                .absolute(211., 41.)
                .size((field_width - 18.) * progress, 2.)
                .radius(1.)
                .fill(tok::accent(0, true))
                .frame_motion(ease(d * 0.7))
                .transition(rune::Transition::opacity())
                .transition_motion(ease(d * 0.35), ease(d * 0.65)),
        );
    }
    if let Some(reason) = error {
        root = root.child(
            text(reason)
                .key("error")
                .transition(rune::Transition::opacity())
                .transition_motion(ease(d), ease(d * 0.5))
                .color(tok::accent(3, true))
                .absolute(20., BAR + 3.),
        );
    }
    if home && s.single() {
        root = root.child(
            el().key("home")
                .transition(rune::Transition::scale(0.965).combined(rune::Transition::opacity()))
                .transition_motion(ease(d), ease(d * 0.5))
                .size(w, h - BAR)
                .absolute(0., BAR)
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
                        .child(text("⌘L   Search or enter an address").color(t.text_secondary))
                        .child(
                            text("Temporary session")
                                .font(rune::TextStyle::new(12., 400.))
                                .color(t.text_secondary),
                        ),
                ),
        );
    }
    for (i, (label, icon, code)) in [
        ("Tabs  ⌘S", "◧", 28),
        ("Split right  ⌘D", "◫", 13),
        ("Split down  ⇧⌘D", "⊟", 14),
        ("Overview  ⌥⌘O", "⊞", 18),
    ]
    .into_iter()
    .enumerate()
    {
        root = root.child(
            interactive(
                el().key(label)
                    .label(label)
                    .role("button")
                    .help(label)
                    .absolute(w - 182. + i as f32 * 34., 10.)
                    .size(32., 32.)
                    .radius(8.)
                    .center()
                    .hover_fill(t.control_off),
                d,
            )
            .child(text(icon).font(tok::type_::TITLE).color(t.text))
            .on_press(move |s: &mut Window, tx: &mut Tx| s.command(code, tx)),
        );
    }
    s.tiles(root, w, h, top, d)
}

pub fn run() {
    let engine = Engine::browser();
    let runtime = engine.runtime();
    rune::orderly_exit();
    let s = Window {
        engine,
        ws: Workspace::new(),
        nav: Navigation::default(),
        field: TextEdit::new(""),
        editing: false,
        invalid: None,
        check: workspace::Check::new(),
        check_url: std::env::var("PLY_CHECK_URL").ok(),
        initial: Some(
            std::env::args()
                .nth(1)
                .filter(|s| !s.starts_with('-'))
                .unwrap_or_default(),
        ),
    };
    AppSpec {
        poll: Some(poll),
        min_size: Some((540., 320.)),
        ..AppSpec::new("Ply", (1180., 780.), || unreachable!(), view)
    }
    .with_state(s)
    .on_close(|s, _| s.engine.stop())
    .on_quit(|s, _| s.engine.stop())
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
