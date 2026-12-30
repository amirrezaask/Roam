use super::*;
impl Window {
    pub(in crate::browser::workspace) fn check_group_create(&mut self, tx: &mut Tx) {
        let key = self.ws.tabs[self.ws.active].key;
        self.command(34, tx);
        assert!(self.editing);
        self.finish_editor("Research", false, 0, tx);
        assert!(!self.editing);
        let group = self.ws.tabs[self.ws.active].group.unwrap();
        assert_eq!(self.ws.group(group).unwrap().name, "Research");
        assert_eq!(self.ws.tabs[self.ws.active].key, key);
        assert!(self.ws.rows().contains(&Row::Group(group)));
        assert!(self.ws.rows().contains(&Row::Tab(key)));
    }

    pub(in crate::browser::workspace) fn check_sidebar(&mut self, tx: &mut Tx) {
        // Exercise the group created and found through the command palette.
        assert_eq!(self.ws.side.groups.len(), 1);
        let group = self.ws.side.groups[0].id;
        let member = self
            .ws
            .tabs
            .iter()
            .position(|t| t.group == Some(group))
            .unwrap();
        self.activate(member, tx);
        let key = self.ws.tabs[self.ws.active].key;
        self.ws.side.menu = Some(Row::Group(group));
        self.menu_action(1008, tx);
        assert!(self.ws.group(group).unwrap().collapsed);
        assert!(!self.ws.rows().contains(&Row::Tab(key)));
        self.ws.check_group_snapshot(group);
        self.ws.side.menu = Some(Row::Group(group));
        self.menu_action(1008, tx);
        assert!(self.ws.rows().contains(&Row::Tab(key)));
        self.close_tab(self.ws.active, tx);
        self.reopen(tx);
        assert_eq!(self.ws.tabs[self.ws.active].group, Some(group));
        assert_eq!(self.ws.label(&self.ws.tabs[self.ws.active]), "Atlas");
        self.ws.side.menu = Some(Row::Group(group));
        self.menu_action(1005, tx);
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
            self.sidebar_resized(215., width);
            assert_eq!(self.ws.side.width(width), 215.);
            self.sidebar_reset_width();
            assert_eq!(self.ws.side.library.width, None);
            assert_eq!(self.ws.active, current);
        }
        let before = self.ws.rows();
        let row = Row::Tab(self.ws.tabs[current].key);
        self.ws.side.drag = Some((row, 100.));
        assert!(self.ws.tracking());
        for delta in [self.ws.prefs.row(), 1., 0., -1.] {
            self.ws.side.track_row(delta, Some(row));
            assert_eq!(self.ws.side.delta, Some(delta));
            assert_eq!(self.ws.rows(), before);
        }
        self.ws.side.drag = None;
        self.ws.side.delta = None;
        self.ws.side.target = None;
        assert!(!self.ws.tracking());
        self.activate(current, tx);
        self.ws.prefs.look.tabs = "Horizontal".into();
        menu(self, Row::Picker, 4, tx);
        assert_eq!(self.ws.active, 0);
        menu(self, Row::Picker, 5, tx);
        assert_eq!(self.ws.active, 1);
        self.ws.prefs.look.tabs = "Vertical".into();
        self.activate(current, tx);
        for i in [6, 7] {
            menu(self, Row::Options, i, tx);
            self.side_input(93, 0., 0., tx);
            assert_eq!(self.ws.active, current);
            assert_ne!(self.ws.displayed().key, self.ws.tabs[current].key);
            self.side_input(95, 0., 0., tx);
            assert_ne!(self.ws.active, current);
            self.activate(current, tx);
        }
        menu(self, Row::Options, 4, tx);
        assert!(self.ws.side.right());
        menu(self, Row::Options, 3, tx);
        assert!(!self.ws.side.visible);
        menu(self, Row::Options, 2, tx);
        self.side_input(85, 0., 0., tx);
        assert!(self.ws.side.visible);
        menu(self, Row::Options, 1, tx);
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
