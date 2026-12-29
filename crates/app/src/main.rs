fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--version")
    {
        println!("Roam {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if !std::env::current_exe()
        .unwrap()
        .ends_with("Roam.app/Contents/MacOS/Roam")
    {
        eprintln!("Run scripts/roam to bundle Roam with Chromium and its sandbox helpers.");
        return;
    }
    if std::env::var_os("ROAM_M0").is_none() {
        browser::run();
        return;
    }
    let started = Instant::now();
    let metrics = std::env::var_os("ROAM_METRICS").is_some();
    let offscreen = std::env::var("ROAM_VIEW").as_deref() != Ok("native");
    let engine = Engine::start(offscreen);
    rune::orderly_exit();
    let runtime = engine.runtime();
    let s = Probe {
        started,
        offscreen,
        engine,
        images: [Pixels::new(), Pixels::new()],
        mode: Mode::Pair,
        mouse: (0, 0),
        last_pointer: None,
        selected: 0,
        ready: false,
        auto: std::env::var_os("ROAM_SMOKE").is_some(),
        step: 0,
        input: None,
        verified: false,
    };
    AppSpec {
        min_size: Some((600., 360.)),
        poll: Some(poll),
        on_key: Some(key),
        ..AppSpec::new("Roam", (1080., 680.), || unreachable!(), view)
    }
    .with_state(s)
    .on_frame_presented(move |_| {
        if metrics {
            eprintln!("present {}", started.elapsed().as_micros())
        }
    })
    .on_close(|s, _| s.engine.stop())
    .on_quit(|s, _| s.engine.stop())
    .run();
    drop(runtime);
}

use browser_engine::Engine;
use rune::{AppSpec, Cx, El, Key, KeyEvent, Pixels, Tx, el, text, tok};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Pair,
    Overview,
    Zoom,
    Palette,
    Slide,
}
struct Probe {
    started: Instant,
    offscreen: bool,
    engine: Engine,
    images: [Pixels; 2],
    mode: Mode,
    mouse: (i32, i32),
    last_pointer: Option<(f32, f32)>,
    selected: usize,
    ready: bool,
    auto: bool,
    step: usize,
    input: Option<Instant>,
    verified: bool,
}

// Layout movement can update local coordinates beneath a stationary pointer.
fn follow_pointer(last: &mut Option<(f32, f32)>, position: (f32, f32), mode: Mode) -> bool {
    last.replace(position) != Some(position) && mode != Mode::Palette
}

fn key(s: &mut Probe, event: &KeyEvent, _: &mut Tx) -> bool {
    if let Key::Text(t) = &event.key
        && s.offscreen
        && s.mode != Mode::Palette
    {
        s.engine.commit(s.selected, t);
        return true;
    }
    false
}
fn poll(s: &mut Probe, _: f64, tx: &mut Tx) -> bool {
    tx.wake_after(Duration::from_millis(8));
    s.engine.pump();
    if let Some(sent) = s.input
        && s.engine.title(0) == "edit Roam 水"
    {
        eprintln!("input_ack_us {}", sent.elapsed().as_micros());
        s.input = None;
    }
    for i in 0..2 {
        if let Some(frame) = s.engine.frame(i) {
            let old = s.images[i].replace(frame.width, frame.height, frame.rgba);
            s.engine.recycle(i, old);
        }
    }
    if !s.ready
        && (0..2)
            .all(|i| !s.engine.title(i).is_empty() && (!s.offscreen || s.images[i].size().0 > 0))
    {
        eprintln!(
            "pages ready {:?} {} {} {:?}",
            s.started.elapsed(),
            s.engine.title(0),
            s.engine.title(1),
            s.images[0].size()
        );
        s.ready = true;
    }
    if s.auto {
        let ms = s.started.elapsed().as_millis();
        if ms > 12000 {
            eprintln!("timeout");
            tx.quit();
        }
        if s.ready && ms > 1500 + s.step as u128 * 500 {
            eprintln!(
                "step {} {:?} {} {}",
                s.step,
                s.started.elapsed(),
                s.engine.title(0),
                s.engine.title(1)
            );
            match s.step {
                0 => s.engine.click(0, 50, 42),
                1 => {
                    s.input = Some(Instant::now());
                    s.engine.commit(0, "Roam 水");
                }
                2 => s.engine.scroll(1, -180),
                3 => {
                    s.verified = s.engine.title(0) == "edit Roam 水"
                        && s.engine.title(1).starts_with("scroll ");
                    tx.resize_window_instant((920., 580.));
                    s.mode = Mode::Overview;
                }
                4 => s.mode = Mode::Slide,
                5 => s.mode = Mode::Palette,
                6 => s.mode = Mode::Zoom,
                7 => {
                    s.mode = Mode::Pair;
                    tx.resize_window_instant((1080., 680.));
                }
                8 => {
                    eprintln!(
                        "input/scroll verification: {}. Frame size {:?}",
                        s.verified,
                        s.images[0].size()
                    );
                    if let Ok(id) = std::env::var("ROAM_EXTENSION_ID") {
                        s.engine.probe_extension(&id);
                    } else {
                        tx.quit();
                    }
                }
                9 => s.engine.probe_toolbar(false),
                10 => {}
                11 => s.engine.probe_toolbar(true),
                _ => tx.quit(),
            }
            s.step += 1;
        }
    }
    true
}
fn view(s: &Probe, cx: &mut Cx<Probe>) -> El {
    let theme = tok::theme(true);
    let (w, h) = cx.window_size();
    let accent = tok::accent(3, true);
    let mut root = el().w_full().h_full().fill(theme.bg);
    for (i, (label, mode)) in [
        ("Pair", Mode::Pair),
        ("Overview", Mode::Overview),
        ("Slide", Mode::Slide),
        ("Zoom", Mode::Zoom),
        ("Palette", Mode::Palette),
    ]
    .into_iter()
    .enumerate()
    {
        root = root.child(
            el().size(90., 30.)
                .radius(8.)
                .absolute(84. + i as f32 * 96., 14.)
                .center()
                .fill(if mode == s.mode {
                    accent
                } else {
                    theme.control_off
                })
                .on_press(move |s: &mut Probe| s.mode = mode)
                .child(text(label).color(theme.text)),
        );
    }
    let side = if s.mode == Mode::Zoom { 12. } else { 158. };
    let width = ((w - side - 20.) / 2.).max(80.);
    if s.mode != Mode::Zoom {
        root = root
            .child(
                text(if s.offscreen {
                    "Rune pixels"
                } else {
                    "Native views"
                })
                .key("path")
                .color(theme.text)
                .absolute(20., 76.),
            )
            .child(
                text("Metal  /  M0")
                    .key("metal")
                    .color(theme.text)
                    .absolute(20., 101.),
            );
        for i in 0..22 {
            let bar = 34. + 28. * (s.started.elapsed().as_secs_f32() * 2. + i as f32 * 0.42).sin();
            root = root.child(
                el().key(format!("bar{i}"))
                    .size(4., bar)
                    .radius(2.)
                    .fill(accent)
                    .absolute(18. + i as f32 * 5.5, 207. - bar / 2.),
            );
        }
    }
    let mut canvas = el()
        .key("canvas")
        .absolute(side, 60.)
        .size((w - side).max(1.), (h - 60.).max(1.))
        .clip_rounded(1.);
    for i in 0..2 {
        let mut x = side + (width + 8.) * i as f32;
        let mut y = 60.;
        let mut pw = width;
        let mut ph = (h - 74.).max(80.);
        match s.mode {
            Mode::Overview => {
                pw *= 0.82;
                ph *= 0.7;
                x += width * 0.09;
                y += 70.;
            }
            Mode::Slide => x -= width * 0.65,
            Mode::Zoom => {
                x = 12.;
                pw = (w - 24.).max(80.);
            }
            _ => {}
        }
        let hide = s.mode == Mode::Zoom && s.selected != i;
        s.engine
            .layout(i, [x as i32, y as i32, pw as i32, ph as i32], hide);
        if !hide && s.offscreen {
            let pane = el()
                .key(if i == 0 { "left" } else { "right" })
                .size(pw, ph)
                .absolute(x - side, y - 60.)
                .radius(10.)
                .clip_rounded(10.)
                .pixels(&s.images[i])
                .on_pointer_move_local(move |s: &mut Probe, p, _| {
                    s.mouse = (p.x as i32, p.y as i32);
                    if follow_pointer(&mut s.last_pointer, (p.window_x, p.window_y), s.mode) {
                        s.selected = i;
                    }
                })
                .on_press(move |s: &mut Probe| {
                    if s.mode == Mode::Palette {
                        return;
                    }
                    s.selected = i;
                    s.engine.click(i, s.mouse.0, s.mouse.1);
                })
                .on_wheel(move |s: &mut Probe, e, _| {
                    s.engine.scroll(i, e.dy as i32);
                    true
                });
            canvas = canvas.child(pane);
        }
    }
    root = root.child(canvas);
    if s.mode == Mode::Palette {
        root = root.child(
            el().key("palette")
                .absolute(w / 2. - 170., h / 2. - 48.)
                .size(340., 96.)
                .radius(16.)
                .center()
                .fill(theme.bg)
                .on_press(|s: &mut Probe| s.mode = Mode::Pair)
                .child(
                    text("Search or run a command…")
                        .font(tok::type_::TITLE)
                        .color(theme.text),
                ),
        );
    }
    root
}

#[cfg(test)]
mod tests {
    use super::{Mode, follow_pointer};
    #[test]
    fn layout_changes_and_palette_do_not_steal_focus() {
        let mut last = Some((240., 110.));
        assert!(!follow_pointer(&mut last, (240., 110.), Mode::Slide));
        assert!(!follow_pointer(&mut last, (300., 114.), Mode::Palette));
        assert!(!follow_pointer(&mut last, (300., 114.), Mode::Pair));
        assert!(follow_pointer(&mut last, (301., 114.), Mode::Pair));
    }
}
mod browser;
