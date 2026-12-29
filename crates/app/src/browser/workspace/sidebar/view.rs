use super::*;
glyph!(
    FOLDER,
    "M2 5Q2 3 4 3H8L10 6H16Q18 6 18 8V15Q18 17 16 17H4Q2 17 2 15Z"
);
glyph!(
    STAR,
    "M10 2L12.5 7L18 8L14 12L15 18L10 15L5 18L6 12L2 8L7.5 7Z"
);
glyph!(
    PAGE,
    "M4 3H16Q18 3 18 5V15Q18 17 16 17H4Q2 17 2 15V5Q2 3 4 3M2 7H18"
);
glyph!(ADD, "M3 10H17M10 3V17");
glyph!(EXPAND, "M5 8L10 13L15 8");
glyph!(DOTS, "M3 10h1M9.5 10h1M16 10h1");
glyph!(PIN, "M7 3H13L12 8L16 12H4L8 8ZM10 12V18");
glyph!(HEART, "M10 17L3 10C-1 4 6 0 10 6C14 0 21 4 17 10Z");
pub(super) const ICONS: [&rune::Icon; 4] = [&FOLDER, &STAR, &HEART, &TOOLS];

impl Workspace {
    pub(in crate::browser::workspace) fn sidebar(
        &self,
        mut root: El,
        w: f32,
        h: f32,
        d: f32,
    ) -> El {
        if !self.side.visible {
            return root;
        }
        let width = self.side.width(w);
        let x = if self.side.right() { w - width } else { 0. };
        let theme = self.prefs.theme();
        root = root.child(
            el().key("rail-material")
                .absolute(x, self.area.get().y)
                .size(width, self.area.get().h)
                .fill(theme.text.alpha(f32::from(self.prefs.look.tint) / 100.))
                .backdrop_blur(f32::from(self.prefs.look.blur))
                .transition(rune::Transition::opacity())
                .transition_motion(ease(d), ease(d * 0.65)),
        );
        let rows = self.rows();
        let limit = self.capacity();
        let offset = self.side.offset.get().min(rows.len().saturating_sub(limit));
        self.side.offset.set(offset);
        let edge = if self.side.right() {
            rune::Edge::Trailing
        } else {
            rune::Edge::Leading
        };
        let mut lifted = None;
        let active = self.displayed();
        let height = self.prefs.row().min(37.);
        let center = (height / 2.).round();
        let frame = |key: String, y: f32, width: f32, left: f32| {
            el().key(key)
                .absolute(left, y)
                .size(width, height)
                .radius(height / 2.)
                .transition(rune::Transition::move_edge(edge).combined(rune::Transition::opacity()))
                .transition_motion(ease(d), ease(d * 0.65))
                .frame_motion(ease(d * 0.86))
        };
        for (i, &r) in rows.iter().skip(offset).take(limit).enumerate() {
            let y = self.row_y(i);
            let mut indent = 10.;
            let mut pixels = None;
            let mut active_row = false;
            let mut accessory = String::new();
            let mut color = theme.text_secondary;
            let mut arrow = None;
            let (label, icon) = match r {
                Row::Heading(s) => {
                    if s == "Groups" && !self.side.groups.is_empty() {
                        accessory = "+".into()
                    }
                    (s.to_owned(), None)
                }
                Row::Add => ("New Group".into(), Some(&ADD)),
                Row::Group(k) => {
                    let g = self.group(k).unwrap();
                    color = tok::accent(g.color % 6, self.prefs.dark);
                    arrow = Some(if g.collapsed { &FORWARD } else { &EXPAND });
                    indent = 26.;
                    active_row = g.collapsed && active.group == Some(k);
                    accessory = self
                        .tabs
                        .iter()
                        .filter(|t| t.group == Some(k))
                        .count()
                        .to_string();
                    let mark = self
                        .tabs
                        .iter()
                        .filter(|t| t.group == Some(k))
                        .map(|t| self.attention(t))
                        .find(|m| !m.is_empty())
                        .unwrap_or_default();
                    (
                        format!("{mark}{}", g.name),
                        Some(ICONS[g.icon % ICONS.len()]),
                    )
                }
                Row::Tab(k) => {
                    let t = &self.tabs[self.index(k).unwrap()];
                    active_row = active.key == k;
                    if !t.pinned {
                        pixels = self.side.icons.get(&t.focused());
                    }
                    if let Some(g) = t.visible_group().and_then(|id| self.group(id)) {
                        indent = 30.;
                        color = tok::accent(g.color % 6, self.prefs.dark).alpha(0.82);
                    }
                    let count = t.ids().count();
                    if count > 1 {
                        accessory = count.to_string()
                    }
                    (
                        self.label(t),
                        Some(if t.favorite {
                            &STAR
                        } else if t.pinned {
                            &PIN
                        } else if self.panes[&t.focused()].kind() == PaneKind::Inspector {
                            &TOOLS
                        } else {
                            &PAGE
                        }),
                    )
                }
                _ => continue,
            };
            let reserve = if matches!(r, Row::Tab(_)) { 24. } else { 0. };
            let heading = matches!(r, Row::Heading(_));
            let mut item = frame(format!("rail-{r:?}"), y, width - 16., x + 8.)
                .label(label.clone())
                .role("button")
                .help(if heading {
                    label.clone()
                } else {
                    format!("{label}  ·  Right-click for actions")
                })
                .fill(if self.side.target == Some(r) {
                    self.prefs.accent().alpha(0.24)
                } else if active_row {
                    if self.prefs.dark {
                        theme.text.alpha(0.13)
                    } else {
                        rune::Color::srgb(0xffffff).alpha(0.68)
                    }
                } else {
                    rune::Color::TRANSPARENT
                })
                .hover_fill(theme.text.alpha(if active_row { 0.09 } else { 0.055 }))
                .hover_motion(ease(d * 0.42), ease(d * 0.62));
            if let Some(ic) = arrow {
                item = item.child(
                    rune::icon(ic, 12.)
                        .absolute(7., 10.)
                        .color(theme.text_secondary),
                );
            }
            if let Some(ic) = icon {
                item = item.child(if let Some(pixels) = pixels {
                    el().absolute(indent, center - 9.)
                        .size(18., 18.)
                        .pixels(pixels)
                } else {
                    rune::icon(ic, 18.)
                        .absolute(indent, center - 9.)
                        .color(color)
                });
                indent += 27.;
            }
            item = item.child(
                text(label)
                    .w(width - indent - reserve - if accessory.is_empty() { 28. } else { 54. })
                    .truncate_fade()
                    .absolute(indent, center - if heading { 7. } else { 8. })
                    .font({
                        let mut style = rune::TextStyle::new(
                            if heading {
                                11.5
                            } else {
                                self.prefs.look.size.into()
                            },
                            if heading { 600. } else { 400. },
                        );
                        if self.prefs.look.mono {
                            style.family = tok::Family::Mono;
                        }
                        style
                    })
                    .color(if heading || r == Row::Add {
                        theme.text_secondary
                    } else {
                        theme.text.alpha(if active_row { 1. } else { 0.86 })
                    }),
            );
            if !accessory.is_empty() {
                item = item.child(
                    text(accessory)
                        .absolute(width - reserve - 42., center - 8.)
                        .font(rune::TextStyle::new(if heading { 16. } else { 12. }, 500.))
                        .color(theme.text_secondary),
                );
            }
            if self.side.drag.is_some_and(|(source, _)| source == r) && self.side.delta != 0. {
                let top = (y + self.side.delta).clamp(self.area.get().y, h - FOOT - height);
                lifted = Some(
                    item.absolute(x + 11., top)
                        .frame_motion(ease(0.))
                        .scale(0.98)
                        .scale_motion(ease(d * 0.55))
                        .fill(theme.control_off)
                        .border(1., theme.text.alpha(0.16)),
                );
            } else {
                root = root.child(item);
            }
        }
        if let Some(row) = lifted {
            root = root.child(row);
        }
        root.child(
            frame("rail-new".into(), h - 42., width - 58., x + 8.)
                .hover_fill(theme.control_off)
                .label("New Tab")
                .role("button")
                .child(
                    rune::icon(&ADD, 17.)
                        .absolute(9., 8.)
                        .color(theme.text_secondary),
                )
                .child(
                    text("New Tab")
                        .absolute(34., 8.)
                        .font(rune::TextStyle::new(13., 500.))
                        .color(theme.text),
                )
                .child(
                    text(self.prefs.key(33).to_owned())
                        .absolute(width - 94., 9.)
                        .font(rune::TextStyle::new(12., 400.))
                        .color(theme.text_secondary),
                ),
        )
        .child(
            frame("rail-options".into(), h - 42., 32., x + width - 40.)
                .label("Sidebar options")
                .role("button")
                .hover_fill(theme.control_off)
                .center()
                .child(rune::icon(&DOTS, 19.).color(theme.text_secondary)),
        )
    }
}
