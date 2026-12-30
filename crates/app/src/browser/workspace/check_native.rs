//! Exercise the regular AppKit workspace with disposable loopback fixtures.
use super::*;

impl Check {
    pub(super) fn check_extensions(&mut self, s: &mut Window, _tx: &mut Tx) -> bool {
        assert!(
            self.after.elapsed() < Duration::from_secs(6),
            "Native fixture stalled at step {}, title {:?}, loading {}, docked {}",
            self.step,
            s.engine.page_title(s.ws.id()),
            s.nav.loading,
            s.engine.dock_visible(s.ws.id())
        );
        let delay = match self.step {
            0 => {
                if s.nav.loading
                    || s.engine.page_title(s.ws.id()) != "Roam local fixture"
                    || !s.engine.dock_visible(s.ws.id())
                {
                    return false;
                }
                // The native toolbar must have received the fixture's action.
                if !s.engine.check_extension_toolbar(false) {
                    return false;
                }
                750
            }
            1 => {
                assert!(s.engine.check_extension_toolbar(true));
                750
            }
            2 => {
                println!("Roam extension fixture verified");
                s.engine.check_close_button();
                2000
            }
            _ => panic!("extension manager did not close with the workspace"),
        };
        eprintln!("Native fixture completed step {}", self.step);
        self.step += 1;
        self.after = std::time::Instant::now() + Duration::from_millis(delay);
        true
    }

    pub(super) fn check_native_smoke(&mut self, s: &mut Window, tx: &mut Tx) -> bool {
        assert!(
            self.after.elapsed() < Duration::from_secs(6),
            "Native fixture stalled at step {}, title {:?}, loading {}, docked {}",
            self.step,
            s.engine.page_title(s.ws.id()),
            s.nav.loading,
            s.engine.dock_visible(s.ws.id())
        );
        let delay = match self.step {
            0 => {
                if s.nav.loading
                    || s.engine.page_title(s.ws.id()) != "Roam smoke ready"
                    || s.engine.presentation_width(s.ws.id()).unwrap_or_default() <= 1.
                {
                    return false;
                }
                self.metal = s.ws.id();
                s.engine.action(self.metal, Action::Page);
                s.engine.click_id(self.metal, 40, 35);
                150
            }
            1 => {
                s.engine.check_insert_text("Roam 水");
                150
            }
            2 => {
                if s.engine.page_title(self.metal) != "edit Roam 水" {
                    return false;
                }
                s.split(false, &format!("{}?scroll", self.url), tx);
                self.inspector = s.ws.id();
                assert_ne!(self.metal, self.inspector);
                assert_eq!(s.engine.browser_count(), 2);
                300
            }
            3 => {
                if s.engine.page_title(self.inspector) != "Roam smoke ready"
                    || s.engine
                        .presentation_width(self.inspector)
                        .unwrap_or_default()
                        <= 1.
                {
                    return false;
                }
                s.engine.check_scroll(self.inspector, -180);
                150
            }
            4 => {
                if !s.engine.page_title(self.inspector).starts_with("scroll ") {
                    return false;
                }
                assert_eq!(s.engine.page_title(self.metal), "edit Roam 水");
                println!("Roam native smoke verified input, scrolling and split pages");
                s.engine.check_close_button();
                2000
            }
            _ => panic!("native smoke window did not close"),
        };
        eprintln!("Native fixture completed step {}", self.step);
        self.step += 1;
        self.after = std::time::Instant::now() + Duration::from_millis(delay);
        true
    }
}

impl Check {
    pub(super) fn check_library_windows(&mut self, s: &mut Window, tx: &mut Tx) -> bool {
        use objc2_app_kit::{NSApplication, NSButton};
        use objc2_foundation::MainThreadMarker;
        let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
        assert!(
            self.after.elapsed() < Duration::from_secs(if self.step == 0 { 10 } else { 4 }),
            "library fixture stalled at {} url={} editing={} windows={:?}",
            self.step,
            s.nav.url,
            s.editing,
            app.windows()
                .iter()
                .map(|w| (
                    w.title().to_string(),
                    w.isVisible(),
                    w.attachedSheet().map(|v| v.title().to_string())
                ))
                .collect::<Vec<_>>()
        );
        if self.step == 0
            && (s.nav.url != self.url
                || s.nav.loading
                || s.engine.page_title(s.ws.id()) != "Roam local fixture")
        {
            return false;
        }
        let windows = [
            (57, "Bookmark", "Save"),
            (155, "Bookmarks", "Done"),
            (156, "Browsing History", ""),
            (157, "Reading List", ""),
            (151, "Tab Overview", ""),
            (161, "Website Permissions", ""),
        ];
        if let Some(&(command, title, action)) = windows.get(self.step / 2) {
            if self.step.is_multiple_of(2) {
                if command == 157 {
                    s.command(158, tx);
                }
                s.command(command, tx);
            } else {
                let Some(window) = app.windows().iter().find_map(|w| {
                    if w.isVisible() && w.title().to_string() == title {
                        Some(w)
                    } else {
                        w.attachedSheet().filter(|v| v.title().to_string() == title)
                    }
                }) else {
                    return false;
                };
                if action.is_empty() {
                    window.performClose(None);
                } else {
                    let button = window
                        .contentView()
                        .unwrap()
                        .subviews()
                        .iter()
                        .filter_map(|v| v.downcast::<NSButton>().ok())
                        .find(|b| b.title().to_string() == action)
                        .unwrap();
                    // SAFETY: AppKit allows a nil sender on the live fixture button.
                    unsafe { button.performClick(None) };
                }
                eprintln!("Verified {title}");
            }
        } else {
            assert!(
                s.ws.menu_bookmarks()
                    .iter()
                    .any(|(_, url)| url == &self.url)
            );
            println!("Roam library windows verified");
            tx.quit();
        }
        self.step += 1;
        self.after = Instant::now() + Duration::from_millis(600);
        true
    }
}
