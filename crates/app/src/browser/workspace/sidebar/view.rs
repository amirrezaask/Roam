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
glyph!(
    TERMINAL,
    "M4 3H16Q18 3 18 5V15Q18 17 16 17H4Q2 17 2 15V5Q2 3 4 3M5.5 7L8.5 10L5.5 13M10.5 13H14.5"
);
glyph!(
    AGENT,
    "M8 4Q8.8 10.2 14 11Q8.8 11.8 8 18Q7.2 11.8 2 11Q7.2 10.2 8 4ZM15 1.5Q15.5 4.5 18.5 5Q15.5 5.5 15 8.5Q14.5 5.5 11.5 5Q14.5 4.5 15 1.5Z"
);
glyph!(ADD, "M3 10H17M10 3V17");
glyph!(EXPAND, "M5 8L10 13L15 8");
glyph!(PIN, "M7 3H13L12 8L16 12H4L8 8ZM10 12V18");
glyph!(HEART, "M10 17L3 10C-1 4 6 0 10 6C14 0 21 4 17 10Z");
pub(super) const ICONS: [&rune::Icon; 4] = [&FOLDER, &STAR, &HEART, &TOOLS];

// Both layouts take their icon from the same pane that supplies the tab title.
pub(super) struct TabIcon {
    pub(super) favicon: Option<Id>,
    pub(super) symbol: &'static str,
    glyph: &'static rune::Icon,
}

impl Workspace {
    pub(super) fn tab_icon(&self, tab: &Tab) -> TabIcon {
        let id = self.tab_label_pane(tab);
        let kind = self.panes[&id].kind();
        let (symbol, glyph) = match kind {
            PaneKind::Terminal => ("terminal", &TERMINAL),
            PaneKind::Agent => ("sparkles", &AGENT),
            PaneKind::Inspector => ("chevron.left.forwardslash.chevron.right", &TOOLS),
            _ if tab.favorite => ("star", &STAR),
            _ if tab.pinned => ("pin.fill", &PIN),
            _ => ("globe", &PAGE),
        };
        let favicon =
            (kind == PaneKind::Browser && self.side.icons.contains_key(&id)).then_some(id);
        TabIcon {
            favicon,
            symbol,
            glyph,
        }
    }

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
        // Native pointer handling owns tab drags. Delegate accessibility presses
        // independently so one physical click cannot also trigger a second action.
        root = root.on_a11y_action(|s: &mut Window, key, action, tx| {
            if action != rune::a11y::Action::Click
                || (s.editing && s.ws.side.editor != Editor::Address)
            {
                return false;
            }
            if let Some(k) = key
                .strip_prefix("rail-topic-")
                .and_then(|id| id.parse().ok())
            {
                s.ws.side.topics.toggle(k);
                return true;
            }
            let Some(k) = key.strip_prefix("rail-tab-").and_then(|id| id.parse().ok()) else {
                return false;
            };
            s.tab_action(96, k, tx);
            true
        });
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
            let mut favicon = None;
            let mut active_row = false;
            let mut accessory = String::new();
            let mut color = theme.text_secondary;
            let mut arrow = None;
            let (label, icon) = match r {
                Row::Topic(k) => {
                    let Some(g) = self.side.topics.header(k) else {
                        continue;
                    };
                    active_row = g.collapsed && g.keys.contains(&active.key);
                    accessory = g.keys.len().to_string();
                    arrow = Some(if g.suggested {
                        &ADD
                    } else if g.collapsed {
                        &FORWARD
                    } else {
                        &EXPAND
                    });
                    indent = 12.;
                    (g.name.clone(), None)
                }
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
                    let icon = self.tab_icon(t);
                    favicon = icon.favicon.and_then(|id| self.side.icons.get(&id));
                    if let Some(g) = t.visible_group().and_then(|id| self.group(id)) {
                        indent = 30.;
                        color = tok::accent(g.color % 6, self.prefs.dark).alpha(0.82);
                    }
                    let count = t.ids().count();
                    if count > 1 {
                        accessory = count.to_string()
                    }
                    (self.label(t), Some(icon.glyph))
                }
                _ => continue,
            };
            let reserve = if matches!(r, Row::Tab(_)) {
                24.
            } else if matches!(r, Row::Topic(_)) {
                14.
            } else {
                0.
            };
            let heading = matches!(r, Row::Heading(_));
            let topic = matches!(r, Row::Topic(_));
            let key = match r {
                Row::Tab(k) => format!("rail-tab-{k}"),
                Row::Topic(k) => format!("rail-topic-{k}"),
                _ => format!("rail-{r:?}"),
            };
            let fill = |hover: bool| {
                if self.side.target == Some(r) {
                    self.prefs.accent().alpha(0.24)
                } else if active_row {
                    if self.prefs.dark {
                        theme.text.alpha(if hover { 0.16 } else { 0.12 })
                    } else {
                        rune::Color::srgb(0xffffff).alpha(if hover { 0.94 } else { 0.76 })
                    }
                } else if topic {
                    theme.text.alpha(if hover {
                        0.16
                    } else if self.prefs.dark {
                        0.11
                    } else {
                        0.085
                    })
                } else if hover {
                    theme.text.alpha(0.055)
                } else {
                    rune::Color::TRANSPARENT
                }
            };
            let mut item = frame(key, y, width - 2. * ROW_INSET, x + ROW_INSET)
                .label(label.clone())
                .fill(fill(false));
            if active_row {
                let edge = if self.prefs.dark {
                    rune::Color::srgb(0x000000).alpha(0.58)
                } else {
                    rune::Color::srgb(0x000000).alpha(0.13)
                };
                item =
                    item.border(1., edge)
                        .shadow(1., 3., rune::Color::srgb(0x000000).alpha(0.045));
            }
            if heading {
                item = item.role("heading");
            } else {
                item = item
                    .role("button")
                    .help(format!("{label}  ·  Right-click for actions"))
                    .hover_fill(fill(true))
                    .hover_motion(ease(d * 0.42), ease(d * 0.62));
            }
            if topic {
                item = item
                    .a11y_actions(&[rune::a11y::Action::Click])
                    .label(format!("{label}, {accessory} tabs"));
            }
            if let Row::Tab(k) = r {
                item = item
                    .role("tab")
                    .a11y_selected(active_row)
                    .a11y_actions(&[rune::a11y::Action::Click])
                    .a11y_action(
                        "show-actions",
                        "Tab Actions…",
                        move |s: &mut Window, tx: &mut Tx| s.tab_action(97, k, tx),
                    )
                    .a11y_action(
                        "sidebar-options",
                        "Sidebar Options…",
                        |s: &mut Window, _: &mut Tx| s.show_menu(Row::Options),
                    )
                    .a11y_action(
                        "close-tab",
                        "Close Tab",
                        move |s: &mut Window, tx: &mut Tx| s.tab_action(98, k, tx),
                    );
            }
            if let Some(ic) = arrow {
                item = item.child(
                    rune::icon(ic, 12.)
                        .absolute(if topic { width - 38. } else { 7. }, center - 6.)
                        .color(theme.text_secondary),
                );
            }
            if let Some(ic) = icon {
                item = item.child(if let Some(site) = favicon {
                    let tile = el()
                        .absolute(indent, center - 10.)
                        .size(20., 20.)
                        .radius(4.);
                    if site.dark && self.prefs.dark {
                        tile.fill(rune::Color::srgb(0xffffff))
                            .child(el().absolute(1., 1.).size(18., 18.).pixels(&site.pixels))
                    } else {
                        tile.pixels(&site.pixels)
                    }
                } else {
                    rune::icon(ic, 20.)
                        .absolute(indent, center - 10.)
                        .color(color)
                });
                indent += 28.;
            }
            item = item.child(
                text(label)
                    // Intrinsic width keeps RTL titles next to the favicon.
                    .max_w(width - indent - reserve - if accessory.is_empty() { 28. } else { 54. })
                    .truncate()
                    .absolute(indent, center - if heading { 7. } else { 8. })
                    .font({
                        let mut style = rune::TextStyle::new(
                            if heading {
                                11.5
                            } else {
                                self.prefs.look.size.into()
                            },
                            if heading || topic {
                                600.
                            } else if active_row || self.prefs.dark {
                                500.
                            } else {
                                400.
                            },
                        );
                        if self.prefs.look.mono {
                            style.family = tok::Family::Mono;
                        }
                        style
                    })
                    .color(if heading || r == Row::Add {
                        theme.text_secondary
                    } else {
                        theme.text.alpha(if active_row && !self.prefs.dark {
                            0.72
                        } else {
                            0.86
                        })
                    }),
            );
            if !accessory.is_empty() {
                item = item.child(
                    text(&accessory)
                        .absolute(
                            width - reserve - 42. - 8. * (accessory.len().saturating_sub(1) as f32),
                            center - 8.,
                        )
                        .font(rune::TextStyle::new(if heading { 16. } else { 12. }, 500.))
                        .color(theme.text_secondary),
                );
            }
            if self.side.drag.is_some_and(|(source, _)| source == r) && self.side.delta != 0. {
                let top = (y + self.side.delta).clamp(self.area.get().y, h - RAIL_PADDING - height);
                lifted = Some(
                    item.absolute(x + ROW_INSET + 3., top)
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
        root
    }
}

impl Workspace {
    pub(in crate::browser) fn start_page(&self, w: f32, h: f32, d: f32) -> El {
        let (left, width) = self.home_rect(w);
        let theme = self.prefs.theme();
        let private = browser_engine::private_window();
        let mut home = el()
            .key("home")
            .transition(rune::Transition::opacity())
            .transition_motion(ease(d * 0.6), ease(d * 0.35))
            .size(width, h - self.chrome_height())
            .absolute(left, self.chrome_height())
            .frame_motion(ease(d));
        let columns = ((width - 40.) / 94.).floor().clamp(1., 8.) as usize;
        let favorites: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| t.favorite && t.key != self.displayed().key)
            .filter_map(|t| Some((t.key, self.label(t), self.link(t)?.url)))
            .filter(|(_, _, url)| url != HOME)
            .take(columns)
            .collect();
        let center = (h - self.chrome_height()) * 0.46;
        let width_used = favorites.len() as f32 * 94.;
        let x = ((width - width_used) / 2.).round();
        if !favorites.is_empty() {
            let top = (center - 80.).max(40.);
            home = home.child(
                text("Favorites")
                    .absolute(x + 11., top - 35.)
                    .font(rune::TextStyle::new(21., 600.))
                    .color(theme.text),
            );
            for (i, (key, label, url)) in favorites.into_iter().enumerate() {
                let initial = label
                    .chars()
                    .find(|c| c.is_alphanumeric())
                    .unwrap_or('★')
                    .to_uppercase()
                    .collect::<String>();
                let color = tok::accent(key % 6, self.prefs.dark);
                home = home.child(
                    el().key(format!("favorite-{key}"))
                        .absolute(x + i as f32 * 94., top)
                        .size(94., 100.)
                        .role("button")
                        .label(label.clone())
                        .help(url.clone())
                        .on_press(move |s: &mut Window, tx: &mut Tx| s.submit(&url, tx))
                        .child(
                            el().absolute(11., 0.)
                                .size(72., 72.)
                                .radius(17.)
                                .fill(color.alpha(0.16))
                                .hover_fill(color.alpha(0.25))
                                .hover_motion(ease(d * 0.4), ease(d * 0.55))
                                .center()
                                .child(
                                    text(initial)
                                        .font(rune::TextStyle::new(34., 500.))
                                        .color(color),
                                ),
                        )
                        .child(
                            el().absolute(3., 78.).size(88., 18.).center().child(
                                text(label)
                                    .w(86.)
                                    .align(rune::Align::Center)
                                    .truncate_fade()
                                    .font(rune::TextStyle::new(12., 400.))
                                    .color(theme.text),
                            ),
                        ),
                );
            }
        } else {
            home = home.child(
                el().absolute(0., center - 50.)
                    .size(width, 60.)
                    .center()
                    .child(
                        text(if private { "Private Browsing" } else { "Ply" })
                            .font(rune::TextStyle::new(if private { 27. } else { 42. }, 600.))
                            .color(theme.text),
                    ),
            );
        }
        let y = center + 40.;
        let actions = [("Bookmarks", 58), ("History", 59), ("Downloads", 61)];
        let pitch = ((width - 20.) / 3.).min(118.);
        for (i, (label, code)) in actions.into_iter().enumerate() {
            home = home.child(
                el().key(format!("start-{code}"))
                    .absolute(((width - 3. * pitch) / 2. + i as f32 * pitch).round(), y)
                    .size(pitch - 4., 34.)
                    .radius(17.)
                    .center()
                    .role("button")
                    .label(label)
                    .help(self.prefs.hint(label, code))
                    .fill(theme.text.alpha(0.045))
                    .hover_fill(theme.text.alpha(0.10))
                    .hover_motion(ease(d * 0.4), ease(d * 0.55))
                    .on_press(move |s: &mut Window, tx: &mut Tx| s.command(code, tx))
                    .child(
                        text(label)
                            .font(rune::TextStyle::new(13., 450.))
                            .color(theme.text),
                    ),
            );
        }
        home
    }
}
