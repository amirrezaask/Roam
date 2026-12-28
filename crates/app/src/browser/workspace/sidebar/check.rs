use super::*;
impl Window {
    pub(in crate::browser::workspace) fn check_sidebar(&mut self, tx: &mut Tx) {
        let key = self.ws.side.groups[0].id;
        assert!(self.ws.rows().contains(&Row::Group(key)));
        let menu = |s: &mut Self, row: Row, index: i32, tx: &mut Tx| {
            s.ws.side.menu = Some(row);
            s.menu_action(1000 + index, tx);
        };
        let current = self.ws.active;
        self.ws.prefs.look.tabs = "Horizontal".into();
        menu(self, Row::Picker, 0, tx);
        assert!(self.ws.tabs[self.ws.active].group.is_none());
        menu(self, Row::Picker, 1, tx);
        assert_eq!(self.ws.tabs[self.ws.active].group, Some(key));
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
        menu(self, Row::Group(key), 4, tx);
        assert_eq!(self.ws.side.library.saved.len(), 1);
        menu(self, Row::Options, 4, tx);
        assert!(self.ws.side.right());
        menu(self, Row::Options, 3, tx);
        assert!(!self.ws.side.visible);
        menu(self, Row::Options, 2, tx);
        self.side_input(85, 0., 0., tx);
        assert!(self.ws.side.visible);
        menu(self, Row::Options, 1, tx);
        menu(self, Row::Group(key), 6, tx);
        assert!(self.ws.side.groups.is_empty());
        menu(self, Row::Options, 8, tx);
        assert_eq!(self.ws.label(&self.ws.tabs[self.ws.active]), "Atlas");
        self.command(29, tx);
        self.command(17, tx);
        assert_eq!(self.ws.tabs.len(), 2);
        self.command(29, tx);
    }
}
