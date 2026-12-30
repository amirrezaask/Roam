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
