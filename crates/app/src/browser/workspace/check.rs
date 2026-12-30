//! Only enabled by the loopback integration fixture in scripts/check-m2.
use super::*;
use std::time::Instant;

#[cfg(debug_assertions)]
#[path = "check_native.rs"]
mod check_native;

pub(crate) struct Check {
    url: String,
    pub(super) step: usize,
    pub(super) after: Instant,
    token: String,
    count: u32,
    midflight: bool,
    chrome_midflight: bool,
    find_step: i32,
    first_match: i32,
    mixed: usize,
    metal: Id,
    inspector: Id,
    pages: usize,
}
impl Check {
    pub(crate) fn new() -> Option<Self> {
        let url = std::env::var("ROAM_CHECK_URL")
            .or_else(|_| std::env::var("ROAM_CHECK_M5_URL"))
            .ok()?;
        let enabled = std::env::var("ROAM_CHECK_M2").as_deref() == Ok("1")
            || cfg!(debug_assertions)
                && (std::env::var("ROAM_CHECK_NATIVE_SMOKE").as_deref() == Ok("1")
                    || std::env::var("ROAM_CHECK_EXTENSIONS").as_deref() == Ok("1"));
        (enabled && url.starts_with("http://127.0.0.1:")).then(|| Self {
            url,
            step: 0,
            after: Instant::now(),
            token: String::new(),
            count: 0,
            midflight: false,
            chrome_midflight: false,
            find_step: 0,
            first_match: 0,
            mixed: 0,
            metal: 0,
            inspector: 0,
            pages: 0,
        })
    }
    fn check_terminal(&mut self, s: &mut Window, tx: &mut Tx) {
        let id = self.metal;
        let output = || s.engine.terminal_value(id, 2);
        eprintln!("M10 step {} busy={}", self.step, s.engine.job_running(id));
        match self.step {
            0 => {
                s.engine.check_page_zoom(s.ws.id());
                s.input(
                    Input {
                        code: 110,
                        ..Default::default()
                    },
                    tx,
                );
                assert_eq!(s.focused_kind(), PaneKind::Terminal);
                self.metal = s.ws.id();
                assert_eq!(s.engine.browser_count(), 1);
            }
            1 => {
                assert_eq!(
                    s.engine.terminal_value(id, 4),
                    "ready",
                    "presented Metal surface, backing scale and focus"
                );
                assert!(!output().trim().is_empty(), "missing prompt");
                assert!(!s.engine.job_running(id), "idle shell reported busy");
                s.engine
                    .terminal_action(id, 200, "cd /private/tmp && printf 'Roam%s\n' Ready");
            }
            2 => {
                assert!(output().contains("RoamReady"));
                assert_eq!(s.engine.terminal_value(id, 3), "/private/tmp");
                self.count = s.engine.terminal_value(id, 9).parse().unwrap();
                s.command(77, tx);
                assert!(!s.zoomed());
                s.ws.tab_mut().focus(0);
                s.input(
                    Input {
                        code: 132,
                        x: id as f32,
                        y: 16.,
                    },
                    tx,
                );
                assert_eq!(s.ws.id(), id);
                assert!(s.zoomed());
                s.engine
                    .terminal_action(id, 200, "sleep 3 && printf 'Roam%s\n' Done");
            }
            3 => {
                s.engine.check_restore();
                assert!(s.engine.terminal_value(id, 9).parse::<u32>().unwrap() > self.count);
                s.command(78, tx);
                assert!(s.engine.job_running(id));
                s.command(15, tx);
                s.engine.terminal_action(id, 201, "");
                assert_eq!(s.ws.id(), id);
                s.command(16, tx);
                s.command(33, tx);
            }
            4 => {
                assert_eq!(s.engine.terminal_value(id, 9), self.count.to_string());
                s.command(26, tx);
            }
            5 => s.command(24, tx),
            6 => {
                s.input(
                    Input {
                        code: 90,
                        x: id as f32,
                        y: 0.,
                    },
                    tx,
                );
            }
            7 => {
                s.command(22, tx);
            }
            8 => {
                assert_eq!(s.ws.id(), id);
                assert!(output().contains("RoamDone"));
                assert!(!s.engine.job_running(id));
                s.input(
                    Input {
                        code: 110,
                        ..Default::default()
                    },
                    tx,
                );
                assert_eq!(s.engine.terminal_value(s.ws.id(), 3), "/private/tmp");
            }
            9 => s.engine.terminal_action(s.ws.id(), 200, "exit"),
            10 => {
                assert_eq!(s.ws.id(), id);
                assert!(output().contains("RoamDone"));
                s.engine.terminal_action(id, 202, "");
            }
            11 => {
                assert!(output().contains("日本"));
                s.engine.terminal_action(id, 203, "");
            }
            12 => {
                assert!(output().matches("日本").count() >= 2);
                assert!(s.engine.terminal_value(id, 7).contains("日本"));
                s.engine.terminal_action(id, 116, "");
                s.engine.terminal_action(id, 115, "");
                s.engine.terminal_action(id, 204, "");
                assert!(s.engine.terminal_value(id, 5).contains("RoamDone"));
                s.input(
                    Input {
                        code: 118,
                        ..Default::default()
                    },
                    tx,
                );
                s.results("$ RoamDone");
                s.finish_editor("$ RoamDone", false, 0, tx);
            }
            13 => {
                assert_eq!(s.engine.terminal_value(id, 6), "found");
                s.engine.terminal_action(id, 205, &self.url);
            }
            14 => {
                assert_eq!(s.focused_kind(), PaneKind::Browser);
                s.command(15, tx);
                assert_eq!(s.ws.id(), id);
                s.engine.terminal_action(id, 114, "");
                s.engine.terminal_action(id, 114, "");
                println!(
                    "M10 verified Ghostty shell, output, directory inheritance, job cancellation, inactive tabs, zoom, detach, extract and shell exit"
                );
                s.engine.check_close_button();
            }
            _ => panic!("terminal shutdown timed out"),
        }
    }
    fn check_mixed(&mut self, s: &mut Window, tx: &mut Tx) {
        match self.mixed {
            0 => {
                self.inspector = s.ws.id();
                self.pages = s.engine.browser_count();
                s.command(13, tx);
                assert_ne!(self.inspector, s.ws.id());
                assert!(s.editing);
            }
            1 => {
                s.engine.click_blank(s.ws.id(), 71);
                let event = std::iter::from_fn(|| s.engine.input())
                    .find(|e| e.code == 132 && e.y == 71.)
                    .expect("inline Metal action");
                s.input(event, tx);
                assert_eq!(s.focused_kind(), PaneKind::Metal);
                self.metal = s.ws.id();
            }
            2 => {
                assert!(s.engine.test_surface_probe(self.metal, true));
                s.perform(Action::Address, tx);
                assert!(s.engine.address_text().is_none());
                s.command(52, tx);
                s.command(44, tx);
                s.command(16, tx);
            }
            3 => {
                assert_eq!(s.ws.id(), self.metal);
                assert!(s.engine.test_surface_probe(self.metal, false));
                s.command(16, tx);
                s.command(24, tx);
                assert!(s.ws.floating.contains(&self.metal));
            }
            4 => {
                assert!(s.engine.test_surface_probe(self.metal, false));
                s.input(
                    Input {
                        code: 90,
                        x: self.metal as f32,
                        y: 0.,
                    },
                    tx,
                );
                assert_eq!(s.ws.id(), self.metal);
                s.command(22, tx);
            }
            5 => {
                assert!(s.engine.test_surface_probe(self.metal, false));
                s.command(26, tx);
                assert_ne!(s.ws.id(), self.metal);
            }
            6 => {
                s.command(27, tx);
                assert_eq!(s.ws.id(), self.metal);
                s.command(30, tx);
                assert!(s.ws.confirming_quit);
            }
            7 => s.engine.cancel_test_quit(),
            8 => {
                assert!(!s.ws.confirming_quit);
                assert!(s.engine.test_surface_probe(self.metal, false));
                s.command(74, tx);
                assert!(!s.engine.needs_quit_confirmation());
                let old = std::mem::replace(&mut s.ws.prefs.look.split, "Same type".into());
                s.command(14, tx);
                s.ws.prefs.look.split = old;
                assert_eq!(s.focused_kind(), PaneKind::Metal);
                assert_ne!(s.ws.id(), self.metal);
                s.command(15, tx);
                s.command(23, tx);
            }
            9 => {
                assert_eq!(s.ws.id(), self.metal);
                assert_eq!(s.engine.browser_count(), self.pages);
                s.command(15, tx);
                s.ws.tab_mut().focus(self.inspector);
                s.select(tx);
                println!(
                    "M9 verified Metal rendering, IME, split, move, zoom, detach, tabs and quit cancellation"
                );
            }
            _ => unreachable!(),
        }
    }
    fn exercise_pointer(s: &mut Window, tx: &mut Tx) {
        let area = s.ws.area.get();
        let gap = s.ws.gap;
        let send = |s: &mut Window, tx: &mut Tx, code, x, y| {
            s.input(Input { code, x, y }, tx);
        };
        let tiles = s.ws.tab().layout(area, gap);
        let a = tiles[0].1;
        let b = tiles[1].1;
        let (ax, bx, y) = (a.x + a.w / 2., b.x + b.w / 2., a.y + 14.);
        send(s, tx, 80, ax, y);
        assert_eq!(s.ws.id(), 1);
        send(s, tx, 81, ax, y);
        send(s, tx, 84, ax, y);
        assert_eq!(s.ws.id(), 0);
        s.perform(Action::Address, tx);
        assert_eq!(s.engine.address_text().as_deref(), Some(s.nav.url.as_str()));
        send(s, tx, 80, bx, y);
        assert_eq!(s.ws.id(), 0);
        s.perform(Action::Page, tx);
        assert!(s.engine.address_text().is_none());
        let divider = b.x - gap / 2.;
        send(s, tx, 81, divider, y);
        send(s, tx, 83, divider - 50., y);
        send(s, tx, 84, divider - 50., y);
        assert!(s.ws.tab().layout(area, gap)[0].1.w < a.w);
        send(s, tx, 82, divider - 50., y);
        assert_eq!(s.ws.tab().layout(area, gap)[0].1.w, a.w);
        for (src, dst) in [(ax, bx), (bx, ax)] {
            send(s, tx, 81, src, y);
            send(s, tx, 83, dst, a.y + a.h / 2.);
            assert_eq!(s.ws.hint, Some((1, 5)));
            assert!(s.ws.lift.is_some());
            send(s, tx, 84, dst, a.y + a.h / 2.);
            assert!(s.ws.lift.is_none());
        }
        assert_eq!(s.ws.tab().ids().collect::<Vec<_>>(), [0, 1]);
        send(s, tx, 81, bx, y);
        send(s, tx, 84, ax, a.y + a.h - 10.);
        assert_eq!(s.ws.tab().neighbor(Up), 0);
        s.command(45, tx);
        assert_eq!(s.ws.id(), 1);
    }
    pub(crate) fn run(&mut self, s: &mut Window, tx: &mut Tx) -> bool {
        if self.step == 29 && self.find_step == 0 {
            self.chrome_midflight |= s.engine.chrome_in_flight();
        }
        if self.step == 8
            && let Some(width) = s.engine.presentation_width(0)
        {
            let full = s.ws.area.get().w;
            if width > full * 0.5 && width < full - 1. {
                self.midflight = true;
            }
        }
        if s.initial.is_some() || Instant::now() < self.after {
            return false;
        }
        #[cfg(debug_assertions)]
        {
            if std::env::var("ROAM_CHECK_EXTENSIONS").as_deref() == Ok("1") {
                return self.check_extensions(s, tx);
            }
            if std::env::var("ROAM_CHECK_NATIVE_SMOKE").as_deref() == Ok("1") {
                return self.check_native_smoke(s, tx);
            }
        }
        if s.engine.checking_tabs() {
            match self.step {
                0 => s.split(false, &self.url.replace("127.0.0.1", "localhost"), tx),
                1 | 4 | 7 => {
                    s.ws.tab_mut().focus(usize::from(self.step == 4));
                    s.select(tx);
                }
                2 | 5 | 8 => s.engine.probe_toolbar(false),
                3 | 6 | 9 => s.engine.probe_toolbar(true),
                10 => {
                    assert!(s.engine.dock_visible(s.ws.id()));
                    s.create_tab(HOME, None, String::new(), tx);
                }
                11 => {
                    assert!(
                        !s.engine.dock_visible(s.ws.id()),
                        "start page exposed Chromium"
                    );
                    s.perform(Action::Address, tx);
                    s.perform(Action::Page, tx);
                }
                12 => {
                    assert!(
                        !s.engine.dock_visible(s.ws.id()),
                        "dismissal exposed Chromium"
                    );
                    s.submit(&self.url, tx);
                }
                13 => {
                    // Loading and the first visible layout can span separate polls.
                    if s.nav.loading || s.nav.url != self.url || !s.engine.dock_visible(s.ws.id()) {
                        assert!(
                            self.after.elapsed() < Duration::from_secs(3),
                            "new tab not ready: id={} url={} loading={} visible={} editing={}",
                            s.ws.id(),
                            s.nav.url,
                            s.nav.loading,
                            s.engine.dock_visible(s.ws.id()),
                            s.editing
                        );
                        return false;
                    }
                    s.engine.probe_toolbar(false);
                }
                14 => s.engine.probe_toolbar(true),
                15 => s.command(33, tx),
                _ => {
                    assert!(s.uses_start_page() && s.editing);
                    assert_eq!(s.focused_kind(), PaneKind::Browser);
                    s.engine.check_address();
                    assert_eq!(s.ws.tab().ids().count(), 1);
                    println!("Tab probe complete");
                    tx.quit();
                }
            }
            self.step += 1;
            self.after =
                Instant::now() + Duration::from_millis(if self.step == 1 { 1800 } else { 750 });
            return true;
        }
        if std::env::var_os("ROAM_CHECK_M11").is_some() {
            return self.exercise_agents(s, tx);
        }
        if self.step == 36 && self.mixed > 0 {
            assert_eq!(s.engine.browser_count(), 0);
            assert_eq!(s.focused_kind(), PaneKind::Metal);
            s.input(
                Input {
                    code: 68,
                    ..Default::default()
                },
                tx,
            );
            assert_eq!(s.focused_kind(), PaneKind::Browser);
            assert_eq!(s.engine.browser_count(), 1);
            assert!(s.editing);
            assert_eq!(s.engine.address_text().as_deref(), Some(""));
            s.engine.check_address();
            println!("M9 verified native-only workspace and direct browser shortcut");
            self.step += 1;
            self.after = Instant::now() + Duration::from_secs(2);
            s.engine.check_close_button();
            return true;
        }
        let title = s.engine.page_title(0);
        let parts: Vec<_> = title.split_whitespace().collect();
        if parts.len() != 3 || parts[0].len() != 36 {
            return false;
        }
        let count = parts[1].parse::<u32>().unwrap();
        if std::env::var_os("ROAM_CHECK_M10").is_some() {
            self.check_terminal(s, tx);
            self.step += 1;
            self.after =
                Instant::now() + Duration::from_millis(if self.step == 1 { 1500 } else { 550 });
            return true;
        }
        let mut delay = 110;
        if self.step == 26 && std::env::var_os("ROAM_CHECK_M9").is_some() && self.mixed < 10 {
            self.check_mixed(s, tx);
            self.mixed += 1;
            self.after = Instant::now() + Duration::from_millis(365);
            return true;
        }
        match self.step {
            0 => {
                self.token = parts[0].into();
                s.split(false, &self.url, tx);
            }
            1 => {
                Self::exercise_pointer(s, tx);
                s.split(true, &self.url, tx);
            }
            2 => {
                s.split(false, &format!("{}?measure", self.url), tx);
                delay = 600;
            }
            3 => {
                let area = s.ws.area.get();
                let tiles = s.ws.tab().layout(area, s.ws.gap);
                assert_eq!(tiles.len(), 4);
                for (_, r) in &tiles {
                    assert!(r.x >= area.x && r.x + r.w <= area.x + area.w);
                    assert!(r.y >= area.y && r.y + r.h <= area.y + area.h);
                }
                let last = tiles.last().unwrap().1;
                assert!((area.x + area.w - last.x - last.w - s.ws.gap).abs() < 0.01);
                self.count = count;
            }
            4 => {
                let result = s.engine.page_title(3);
                if !result.starts_with("Roam scroll ") || count <= self.count {
                    self.after = Instant::now() + Duration::from_millis(150);

                    return false;
                }
                println!("{result}");
                eprintln!("Sibling timer progressed {} ticks", count - self.count);
                s.command(41, tx);
                assert_eq!(s.ws.id(), 0);
            }
            5 | 6 => assert!(!s.ws.tab().overview),
            7 => {
                s.command(16, tx);
                delay = 350;
            }
            8 => {
                assert!(s.zoomed(), "zoom state changed before presentation");
                assert_eq!(s.ws.id(), 0, "zoom target changed before presentation");
                let w = s.engine.presentation_width(0).unwrap();
                assert!(
                    (w - s.ws.area.get().w).abs() < 1.,
                    "zoom did not settle: {w}"
                );
                assert_eq!(
                    self.midflight,
                    s.duration() > 0.,
                    "expected intermediate presented zoom bounds only with motion enabled"
                );
                eprintln!(
                    "Zoom presentation verified, intermediate frame = {}",
                    self.midflight
                );
                assert!(s.zoomed());
                let focused = s.ws.id();
                s.unzoom(tx);
                assert!(!s.zoomed());
                assert_eq!(s.ws.id(), focused);
                assert_eq!(s.ws.tab().layout(s.ws.area.get(), s.ws.gap).len(), 4);
            }
            9 => s.command(49, tx),
            10 => s.command(19, tx),
            11 => s.command(45, tx),
            12 => s.command(53, tx),
            13 => s.command(20, tx),
            14 => s.command(22, tx),
            15 => s.command(23, tx),
            16 => {
                assert_eq!(s.ws.id(), 0);
                s.command(24, tx);
            }
            17 => {
                s.engine.check_hover();
                println!("Verified circular toolbar and pane hover feedback");
                s.engine.check_aux_close();
                let event = std::iter::from_fn(|| s.engine.input())
                    .find(|e| e.code == 90)
                    .expect("detached close");
                s.input(event, tx);
                assert!(s.ws.floating.is_empty());
                println!("Verified Settings, Downloads and detached pane close buttons");
            }
            18 => s.command(21, tx),
            19 => s.command(15, tx),
            20 => s.command(17, tx),
            21 => {
                s.command(15, tx);
                delay = 320;
            }
            22 => {
                let rects = s.ws.tab().layout(s.ws.area.get(), s.ws.gap);
                let (from, a) = rects[0];
                let (to, b) = rects[1];
                s.input(
                    Input {
                        code: 81,
                        x: a.x + 60.,
                        y: a.y + 12.,
                    },
                    tx,
                );
                s.input(
                    Input {
                        code: 83,
                        x: b.x + b.w / 2.,
                        y: b.y + b.h / 2.,
                    },
                    tx,
                );
                assert_eq!(s.ws.id(), from);
                assert_eq!(s.ws.hint, Some((to, 5)));
                delay = 255;
            }
            23 => {
                let width = s.engine.presentation_width(s.ws.id()).unwrap();
                let full = s.ws.tab().layout(s.ws.area.get(), s.ws.gap)[0].1.w;
                assert_eq!(
                    width < full * 0.95,
                    s.duration() > 0.,
                    "drag width {width}, resting width {full}"
                );
                eprintln!("Drag presentation verified, {width:.1} of {full:.1} points");
                s.input(
                    Input {
                        code: 31,
                        ..Default::default()
                    },
                    tx,
                );
                assert!(s.ws.drag.is_none() && s.ws.hint.is_none() && s.ws.lift.is_none());
                delay = 310;
            }
            24 => {
                let width = s.engine.presentation_width(s.ws.id()).unwrap();
                let full = s.ws.tab().layout(s.ws.area.get(), s.ws.gap)[0].1.w;
                assert!(
                    (width - full).abs() < 1.,
                    "cancel did not settle: {width} vs {full}"
                );
                let previous = s.ws.motion;
                for _ in 0..3 {
                    s.command(25, tx);
                }
                assert_eq!(previous, s.ws.motion);
            }
            25 => {
                s.perform(Action::DevTools, tx);
                assert_eq!(s.focused_kind(), PaneKind::Inspector);
                delay = 750;
            }
            26 => {
                assert!(s.engine.presentation_width(s.ws.id()).unwrap() > 10.);
                assert!(s.engine.page_title(s.ws.id()).contains("127.0.0.1"));
                s.perform(Action::Address, tx);
                assert!(s.engine.address_text().is_none());
                s.command(21, tx);
                assert_eq!(s.ws.panes.len(), 5);
                s.command(15, tx);
                assert_eq!(s.focused_kind(), PaneKind::Browser);
                delay = 300;
            }
            27 => {
                s.split(false, &self.url, tx);
                s.perform(Action::DevTools, tx);
                assert_eq!(s.focused_kind(), PaneKind::Inspector);
                s.command(40, tx);
                assert_eq!(s.focused_kind(), PaneKind::Browser);
                s.command(15, tx);
                assert!(s.ws.panes.values().all(|p| p.kind() != PaneKind::Inspector));
                delay = 360;
            }
            28 => {
                assert_eq!(parts[0], self.token);
                assert_eq!(parts[2], "360");
                assert_eq!(s.ws.panes.len(), 4);
                assert_eq!(s.ws.tabs.len(), 1);
                assert!(s.ws.floating.is_empty());
                println!(
                    "M2 verified live form and scroll state, visible tiles and sibling timer, layout and lifecycle"
                );
                if std::env::var_os("ROAM_CHECK_M3").is_some() {
                    s.command(33, tx);
                    assert_eq!(s.ws.active, 1);
                    assert!(s.uses_start_page());
                    assert!(s.editing);
                    assert_eq!(s.engine.address_text().as_deref(), Some(""));
                    assert!(s.nav.url.is_empty() || s.nav.url == HOME);
                    s.finish_editor(&self.url, false, 0, tx);
                    assert_eq!(s.ws.tabs.len(), 2);
                    s.command(34, tx);
                    assert!(!s.editing);
                    s.command(35, tx);
                    s.finish_editor("Atlas", false, 0, tx);
                    s.command(26, tx);
                    assert_eq!(s.ws.active, 0);
                    s.command(36, tx);
                    s.results("@atlas");
                    s.finish_editor("@atlas", false, 0, tx);
                    assert_eq!(s.ws.active, 1);
                    s.command(38, tx);
                    assert!(!s.editing);
                    s.command(33, tx);
                    s.perform(Action::Address, tx);
                    s.finish_editor(&format!("{}?links", self.url), false, 0, tx);
                    delay = 600;
                } else {
                    s.perform(Action::DevTools, tx);
                    s.engine.check_close_button();
                    delay = 2000;
                }
            }
            29 => {
                assert_eq!(s.ws.tabs.len(), 3);
                assert!(s.nav.url.ends_with("?links"));
                let id = s.ws.id();
                if self.find_step == 0 {
                    assert_eq!(
                        self.chrome_midflight,
                        s.duration() > 0.,
                        "sidebar and address presentation"
                    );
                    assert!(!s.engine.chrome_in_flight(), "chrome did not settle");
                    println!(
                        "Verified sidebar and address transition, intermediate frame = {}",
                        self.chrome_midflight
                    );
                    s.command(139, tx);
                    assert_eq!(s.engine.find_probe(id, 0), 0);
                    s.command(140, tx);
                } else {
                    let result = s.engine.find_probe(id, self.find_step);
                    assert!(result >= 0, "find field lost focus");
                    if result == 0
                        || (self.find_step == 3 && result == self.first_match)
                        || (self.find_step == 4 && result != self.first_match)
                    {
                        self.after = Instant::now() + Duration::from_millis(30);
                        return false;
                    }
                    match self.find_step {
                        // Chromium can report the total before selecting a match.
                        1 => s.command(141, tx),
                        2 => {
                            self.first_match = result;
                            s.command(141, tx);
                        }
                        3 => s.command(142, tx),
                        4 => {
                            assert_eq!(s.engine.find_probe(id, -1), 0);
                            s.command(140, tx);
                        }
                        5 => s.command(143, tx),
                        6 => println!(
                            "Verified live Chromium find, next, previous, no results and page focus"
                        ),
                        _ => unreachable!(),
                    }
                }
                if self.find_step < 6 {
                    self.find_step += 1;
                    self.after = Instant::now() + Duration::from_millis(60);
                    return true;
                }
                s.engine.click_id(id, 35, 45);
                delay = 520;
            }
            30 => {
                assert!(s.nav.url.ends_with("?same"), "same-site URL {}", s.nav.url);
                assert_eq!(s.ws.tab().ids().count(), 1);
                s.engine.click_id(s.ws.id(), 35, 45);
                delay = 650;
            }
            31 => {
                assert_eq!(
                    s.ws.tab().ids().count(),
                    2,
                    "external link in {}",
                    s.nav.url
                );
                assert!(s.nav.url.contains("localhost:"));
                let source = s.ws.id();
                s.command(68, tx);
                assert!(s.editing, "a new browser split should be ready for typing");
                assert_eq!(s.engine.address_text().as_deref(), Some(""));
                s.engine.check_address();
                s.command(15, tx);
                assert_eq!(s.ws.id(), source);
                assert!(s.nav.url.contains("localhost:"));
                assert!(!s.editing);
                s.command(29, tx);
                s.check_sidebar(tx);
                delay = 400;
            }
            32 => {
                assert_eq!(s.ws.tabs.len(), 1);
                assert_eq!(s.ws.tab().ids().count(), 4);
                assert_eq!(parts[0], self.token);
                println!(
                    "M3 verified flat tabs, sidebar, palette, immediate empty tabs, same-site and external links"
                );
                if std::env::var_os("ROAM_CHECK_M8").is_some() {
                    s.ws.prefs.startup.suspend = true;
                    s.create_tab(&self.url, None, String::new(), tx);
                    s.ws.tabs[0].inactive_since = Some(Instant::now() - Duration::from_secs(901));
                    s.lifecycle(Instant::now());
                    assert!(s.ws.frozen.contains(&0));
                    assert!(!s.ws.frozen.contains(&s.ws.id()));
                    delay = 450;
                } else {
                    s.engine.check_close_button();
                    delay = 2000;
                }
            }
            33 => {
                self.count = count;
                delay = 650;
            }
            34 => {
                assert_eq!(self.count, count, "inactive timer ran while suspended");
                s.activate(0, tx);
                assert!(s.ws.frozen.is_empty());
                delay = 650;
            }
            35 => {
                assert!(count > self.count, "timer failed to resume");
                assert_eq!(parts[0], self.token);
                println!("M8 verified suspension and in-place resume");
                if self.mixed > 0 {
                    s.insert_pane(Pane::Metal, false, tx);
                    s.command(22, tx);
                    while s.ws.tabs.len() > 1 {
                        s.close_tab(0, tx);
                    }
                    delay = 650;
                } else {
                    s.engine.check_close_button();
                    delay = 2000;
                }
            }
            _ => panic!("main close button did not exit"),
        }

        self.step += 1;
        self.after = Instant::now() + Duration::from_millis(delay);
        true
    }
}

// Drive real tab selection in a disposable loopback profile. Advance the idle
// clock between visits so the test need not wait a minute for each page.
#[cfg(debug_assertions)]
impl Window {
    pub(in crate::browser) fn check_power(&mut self, tx: &mut Tx) -> bool {
        if self.nav.loading
            || !self.nav.url.starts_with("http://127.0.0.1:")
            || self.engine.page_title(self.ws.id()) != "Roam power ready"
        {
            return false;
        }
        let count = self.ws.tabs.len();
        let saver = self.ws.prefs.startup.memory_saver;
        if saver {
            self.trim_memory(Instant::now() + Duration::from_secs(61));
            let live = count - self.ws.side.pending.len();
            // The first visited page contains a form and must remain live.
            if live > 13 {
                return false;
            }
        }
        if self.ws.active > 0 {
            self.activate(self.ws.active - 1, tx);
        } else {
            let live = count - self.ws.side.pending.len();
            assert_eq!(live, if saver { 13 } else { count });
            assert!(self.engine.has_page(self.ws.tabs[count - 1].focused()));
            assert_eq!(
                self.engine.has_page(self.ws.tabs[count - 2].focused()),
                !saver
            );
            println!("Power verified {live} live of {count}");
            self.check_power = false;
            self.activate(count - 2, tx);
            if !saver {
                tx.quit();
            }
        }
        true
    }
}
