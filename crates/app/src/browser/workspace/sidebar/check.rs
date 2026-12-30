use super::*;
impl Window {
    pub(in crate::browser::workspace) fn check_sidebar(&mut self, tx: &mut Tx) {
        assert!(self.ws.side.groups.is_empty());
        assert!(
            self.ws.side.icons.contains_key(&0),
            "Chromium favicon missing from vertical tabs"
        );
        let menu = |s: &mut Self, row: Row, index: i32, tx: &mut Tx| {
            s.ws.side.menu = Some(row);
            s.menu_action(1000 + index, tx);
        };
        let current = self.ws.active;
        let rail = self.ws.rail_width();
        let width = self.ws.area.get().w + rail;
        assert!(rail > 0.);
        for right in [true, false] {
            self.ws.side.library.right = right;
            let x = |edge| if right { width - edge } else { edge };
            for (code, edge) in [(81, rail - 4.), (83, 210.), (84, 215.)] {
                self.side_input(code, x(edge), 78., tx);
            }
            assert_eq!(self.ws.side.width(width), 219.);
            assert!(!self.ws.side.resizing());
            self.side_input(82, x(rail - 4.), 78., tx);
            assert_eq!(self.ws.side.library.width, None);
            assert_eq!(self.ws.active, current);
        }
        let y = self.ws.row_y(0) + 10.;
        let step = self.ws.prefs.row();
        let before = self.ws.rows();
        self.side_input(81, 44., y, tx);
        assert!(self.ws.tracking());
        for delta in [step, 1., 0., -1.] {
            self.side_input(83, 44., y + delta, tx);
            assert_eq!(self.ws.side.delta, Some((y + delta) - y));
            assert_eq!(self.ws.rows(), before);
        }
        self.side_input(84, 44., y, tx);
        assert!(!self.ws.tracking());
        assert_eq!(self.ws.rows(), before);
        self.activate(current, tx);
        self.ws.prefs.look.tabs = "Horizontal".into();
        menu(self, Row::Picker, 2, tx);
        assert_eq!(self.ws.active, 0);
        menu(self, Row::Picker, 3, tx);
        assert_eq!(self.ws.active, 1);
        self.ws.prefs.look.tabs = "Vertical".into();
        self.activate(current, tx);
        for i in [5, 6] {
            menu(self, Row::Options, i, tx);
            self.side_input(93, 0., 0., tx);
            assert_eq!(self.ws.active, current);
            assert_ne!(self.ws.displayed().key, self.ws.tabs[current].key);
            self.side_input(95, 0., 0., tx);
            assert_ne!(self.ws.active, current);
            self.activate(current, tx);
        }
        menu(self, Row::Options, 3, tx);
        assert!(self.ws.side.right());
        menu(self, Row::Options, 2, tx);
        assert!(!self.ws.side.visible);
        menu(self, Row::Options, 1, tx);
        self.side_input(85, 0., 0., tx);
        assert!(self.ws.side.visible);
        menu(self, Row::Options, 0, tx);
        self.activate(1, tx);
        assert_eq!(self.ws.label(&self.ws.tabs[self.ws.active]), "Atlas");
        self.command(29, tx);
        self.command(17, tx);
        assert_eq!(self.ws.tabs.len(), 2);
        for layout in ["Horizontal", "Vertical"] {
            self.ws.prefs.look.tabs = layout.into();
            self.perform(Action::Address, tx);
            let draft = self.engine.address_text().unwrap();
            self.ws.side.library.width = Some(400.);
            for w in [540., 610., 779., 780., 899., 900., 1050.] {
                self.toolbar(w);
                self.engine.check_address();
                assert_eq!(self.engine.address_text().unwrap(), draft);
            }
            self.ws.side.library.width = None;
            if !self.ws.horizontal() {
                let visible = self.ws.side.visible;
                for expected in [!visible, visible] {
                    self.command(28, tx);
                    self.toolbar(1050.);
                    assert_eq!(self.ws.side.visible, expected);
                    self.engine.check_address();
                    assert_eq!(self.engine.address_text().unwrap(), draft);
                }
            }
            self.engine.check_suggestions();
            let url = self.nav.url.clone();
            self.finish_editor("  ", false, 0, tx);
            assert!(!self.editing);
            assert_eq!(self.nav.url, url);
            assert_eq!(self.ws.tabs.len(), 2);
            self.engine.check_tab_close();
            self.engine.check_browser_menus();
        }
        for (command, prefix) in [(58, "*"), (59, "~")] {
            self.command(command, tx);
            self.engine.check_library(prefix);
            self.perform(Action::Page, tx);
        }
        self.engine.check_download_views();
        println!("Verified native Bookmarks and History searches and Downloads progress");
        let background = self.ws.tabs[self.ws.active].key;
        self.activate(1 - self.ws.active, tx);
        let focus = self.ws.id();
        self.perform(Action::Address, tx);
        let draft = self.engine.address_text().unwrap();
        self.side_input(98, background as f32, 0., tx);
        assert_eq!(self.ws.id(), focus);
        assert_eq!(self.ws.tabs.len(), 1);
        for layout in ["Horizontal", "Vertical"] {
            self.ws.prefs.look.tabs = layout.into();
            self.toolbar(1050.);
            self.engine.check_address();
            assert_eq!(self.engine.address_text().unwrap(), draft);
        }
        self.perform(Action::Page, tx);
        self.side_input(98, background as f32, 0., tx);
        assert_eq!(self.ws.id(), focus);
        self.command(17, tx);
        assert_eq!(self.ws.tabs.len(), 2);
        self.side_input(98, self.ws.tabs[self.ws.active].key as f32, 0., tx);
        assert_eq!(self.ws.id(), focus);
    }
}
