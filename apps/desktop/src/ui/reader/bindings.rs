use super::controls::{arrows, chip};
use super::*;
use koma_desktop::options::neighbor;
use koma_desktop::resolution::SHARPENS;

impl Desk {
    pub(super) fn run_reader_command(
        &mut self,
        command: ReaderCommand,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use ReaderCommand::*;
        match command {
            Previous => self.logical_turn(-1),
            Next => self.logical_turn(1),
            Left => self.turn(-1),
            Right => self.turn(1),
            PreviousBook => self.change_book(-1, w, cx),
            NextBook => self.change_book(1, w, cx),
            Reverse => self.set_mode(self.mode().reverse()),
            Spread => self.toggle_spread(),
            Fit => self.toggle_fit(),
            Jump | Strip => self.open_panel(Panel::Pages, w, cx),
            Options => self.open_panel(Panel::Options, w, cx),
            Tools => self.open_page_menu(None, w, cx),
            Controls => self.reader.toggle_controls(!self.reader.controls),
            Play => self.reader.play(!self.reader.automatic),
            Retry => self.retry_visible(),
            ZoomIn => self.zoom(self.reader.zoom * 1.2),
            ZoomOut => self.zoom(self.reader.zoom / 1.2),
            ResetZoom => self.zoom(1.),
            Sharpen => self.sharpen(w, cx),
        }
    }
    pub(in crate::ui) fn capture_reader_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(command) = self.reader.capture else {
            return false;
        };
        let key = e.keystroke.key.as_str();
        let modifiers = e.keystroke.modifiers;
        if key == "escape" {
            self.close_reader_panel(w, cx);
            w.focus(&self.focus, cx);
        } else if modifiers.control || modifiers.alt || modifiers.platform || modifiers.shift {
            self.reader.notice = "Use a key without modifiers. Esc cancels.".into();
        } else if !e.is_held {
            match self.lib.reader.bind(command, key) {
                Ok(()) => {
                    self.reader.capture = None;
                    self.reader.notice.clear();
                    self.save();
                }
                Err(message) => self.reader.notice = message.into(),
            }
        }
        cx.notify();
        true
    }
    pub(super) fn side_input(&self, mut target: Div, cx: &Context<Self>) -> Div {
        for (index, button) in [NavigationDirection::Back, NavigationDirection::Forward]
            .into_iter()
            .enumerate()
        {
            let button = MouseButton::Navigate(button);
            target = target
                .on_mouse_down(
                    button,
                    cx.listener(move |s, _, _, cx| {
                        s.reader.side_press = Some(index);
                        s.reader.tap = None;
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_up_out(button, cx.listener(|s, _, _, _| s.reader.side_press = None))
                .on_mouse_up(
                    button,
                    cx.listener(move |s, _, w, cx| {
                        if s.reader.side_press.take() != Some(index) || !w.is_window_active() {
                            return;
                        }
                        if let Some(action) = s.reader.capture {
                            match s.lib.reader.bind_side(index, action) {
                                Ok(()) => {
                                    s.reader.capture = None;
                                    s.reader.notice.clear();
                                    s.save();
                                }
                                Err(error) => s.reader.notice = error.into(),
                            }
                        } else if s.reader.panel == Panel::Closed
                            && s.lib.reader.side_buttons
                            && let Some(command) = s.lib.reader.side_actions[index]
                        {
                            s.run_reader_command(command, w, cx);
                        }
                        cx.notify();
                        cx.stop_propagation();
                    }),
                );
        }
        target
    }
    fn key_row(&self, label: &'static str, keys: Vec<AnyElement>) -> AnyElement {
        setting_row(
            label,
            "",
            row()
                .flex_wrap()
                .justify_end()
                .children(keys)
                .into_any_element(),
            self.theme(),
        )
    }
    fn fixed_key(&self, key: &'static str) -> AnyElement {
        chip(self.theme()).child(key).into_any_element()
    }
    fn command_row(
        &self,
        cx: &Context<Self>,
        command: ReaderCommand,
        fixed: &[&'static str],
    ) -> AnyElement {
        let t = self.theme();
        let name = ReaderCommand::ALL
            .iter()
            .find(|(a, _, _)| *a == command)
            .map_or("", |(_, name, _)| *name);
        let mut keys = fixed
            .iter()
            .map(|key| self.fixed_key(key))
            .collect::<Vec<_>>();
        let key = self.lib.reader.binding(command);
        let waiting = self.reader.capture == Some(command);
        let shown = if waiting {
            self.tr("Press a key").to_string()
        } else if key.is_empty() {
            "+".to_string()
        } else {
            key.to_uppercase()
        };
        keys.push(
            self.trigger(
                format!("assign-{command:?}"),
                format!("{} · {}", self.tr("Assign"), self.tr(name)),
                cx,
                move |s, w, cx| {
                    s.reader.capture = Some(command);
                    s.reader.notice.clear();
                    w.focus(&s.focus, cx);
                },
            )
            .rounded(px(4.))
            .child(
                chip(t)
                    .when(waiting, |el| el.text_color(rgb(t.coral)))
                    .child(shown),
            )
            .into_any_element(),
        );
        if waiting {
            if !key.is_empty() {
                keys.push(self.button(
                    cx,
                    format!("clear-{command:?}"),
                    ButtonKind::Quiet,
                    "Clear key",
                    move |s, _, _| {
                        s.lib.reader.clear_binding(command);
                        s.reader.capture = None;
                        s.save();
                    },
                ));
            }
            keys.push(self.button(
                cx,
                "cancel-reader-key",
                ButtonKind::Quiet,
                "Cancel",
                |s, _, _| s.reader.capture = None,
            ));
        }
        self.key_row(name, keys)
    }
    pub(super) fn key_rows(&self, cx: &Context<Self>) -> Div {
        use ReaderCommand::*;
        let (next, previous) = arrows(self.mode().rtl());
        let mut area = column()
            .child(self.command_row(cx, Next, &[next, "Space"]))
            .child(self.command_row(cx, Previous, &[previous]))
            .child(self.key_row(
                "First and last page",
                vec![self.fixed_key("Home"), self.fixed_key("End")],
            ));
        for command in [
            Strip,
            Spread,
            Reverse,
            Fit,
            Play,
            Controls,
            Left,
            Right,
            PreviousBook,
            NextBook,
            Jump,
            Options,
            Tools,
            Retry,
            ZoomIn,
            ZoomOut,
            ResetZoom,
        ] {
            area = area.child(self.command_row(cx, command, &[]));
        }
        if SHARPENS {
            area = area.child(self.command_row(cx, Sharpen, &[]));
        }
        for (index, label) in ["Mouse button 4", "Mouse button 5"].into_iter().enumerate() {
            let action = self.lib.reader.side_actions[index];
            let name = ReaderCommand::ALL
                .iter()
                .find(|(a, _, _)| Some(*a) == action)
                .map_or("None", |(_, name, _)| *name);
            let control = if action.is_some() {
                self.button(
                    cx,
                    format!("clear-side-{index}"),
                    ButtonKind::Secondary,
                    name,
                    move |s, _, _| {
                        s.lib.reader.side_actions[index] = None;
                        s.save();
                    },
                )
            } else {
                self.fixed_key(name)
            };
            area = area.child(self.key_row(label, vec![control]));
        }
        let t = self.theme();
        area.child(
            row()
                .flex_wrap()
                .mt(px(18.))
                .gap(px(16.))
                .text_color(rgb(t.second))
                .child(local_label("Click a key, then press the new one.", cx))
                .child(self.button(
                    cx,
                    "restore-reader-keys",
                    ButtonKind::Quiet,
                    "Reset all",
                    |s, _, _| {
                        s.lib.reader.reset_bindings();
                        s.reader.capture = None;
                        s.save();
                    },
                )),
        )
    }
    pub(super) fn zone_rows(&self, cx: &Context<Self>) -> Div {
        const PRESETS: [(TapPreset, &str, &str); 3] = [
            (TapPreset::Classic, "zones-classic", "Three columns"),
            (TapPreset::Vertical, "zones-vertical", "Three rows"),
            (TapPreset::Custom, "zones-custom", "Custom"),
        ];
        let o = &self.lib.reader;
        let t = self.theme();
        let preset = self.pick(
            cx,
            "reader-zones",
            "Tap areas",
            PRESETS
                .map(|(_, id, label)| (id.to_string(), self.tr(label).to_string()))
                .to_vec(),
            PRESETS.iter().position(|p| p.0 == o.preset).unwrap_or(0),
            |s, i, _, _| {
                s.lib.reader.preset = PRESETS[i].0;
                s.save();
            },
        );
        let mut area = column().child(setting_row("Tap areas", "", preset, t));
        if o.preset != TapPreset::Custom {
            let edge = o.tap_zone;
            return area.child(setting_row(
                "Edge tap",
                "",
                self.stepper(
                    cx,
                    "reader-tap",
                    format!("{edge}%"),
                    move |s, delta, _, _| {
                        s.lib.reader.tap_zone =
                            neighbor(&[0, 20, 25, 33, 40, 45], u32::from(edge), delta) as u8;
                        s.save();
                    },
                ),
                t,
            ));
        }
        let (columns, rows) = o.grid.ratios();
        for (axis, parts, names) in [
            (0, columns, ["Left", "Center", "Right"]),
            (1, rows, ["Top", "Middle", "Bottom"]),
        ] {
            for (i, part) in parts.into_iter().enumerate() {
                area = area.child(setting_row(
                    names[i],
                    "",
                    self.stepper(
                        cx,
                        format!("zone-size-{axis}-{i}"),
                        format!("{part}%"),
                        move |s, delta, _, _| {
                            let j = (i + 1) % 3;
                            let step = 5 * delta as i16;
                            let a = i16::from(parts[i]) + step;
                            let b = i16::from(parts[j]) - step;
                            if a < 10 || b < 10 {
                                return;
                            }
                            let mut next = parts;
                            next[i] = a as u8;
                            next[j] = b as u8;
                            let (c, r) = if axis == 0 {
                                (next, rows)
                            } else {
                                (columns, next)
                            };
                            if s.lib.reader.grid.resize(c, r) {
                                s.save();
                            }
                        },
                    ),
                    t,
                ));
            }
        }
        area
    }
    pub(super) fn tap_areas(&self, cx: &Context<Self>) -> AnyElement {
        let (cols, rows, cells) = self.lib.reader.zones();
        let custom = self.lib.reader.preset == TapPreset::Custom;
        let rtl = self.mode().rtl();
        let t = self.theme();
        let (width, height) = self.stage_size();
        let mut overlay = div()
            .absolute()
            .top_0()
            .left_0()
            .w(px(width))
            .h(px(height))
            .occlude();
        let mut y = 0.;
        for (r, row_height) in rows.into_iter().enumerate() {
            let mut x = 0.;
            let h = f32::from(row_height) / 100.;
            for (c, column_width) in cols.into_iter().enumerate() {
                let w = f32::from(column_width) / 100.;
                let index = r * 3 + c;
                let action = cells[index];
                let meaning = match action {
                    TapAction::Left if !custom && rtl => TapAction::Next,
                    TapAction::Left if !custom => TapAction::Previous,
                    TapAction::Right if !custom && rtl => TapAction::Previous,
                    TapAction::Right if !custom => TapAction::Next,
                    other => other,
                };
                let ink = match meaning {
                    TapAction::Next => t.accent,
                    TapAction::Previous => t.coral,
                    _ => t.ink,
                };
                if column_width != 0 && row_height != 0 {
                    let cell = if custom {
                        self.trigger(
                            format!("zone-{index}"),
                            meaning.label(),
                            cx,
                            move |s, _, _| {
                                let at = TapAction::ALL
                                    .iter()
                                    .position(|a| *a == action)
                                    .unwrap_or_default();
                                s.lib.reader.grid.cells[index] =
                                    TapAction::ALL[(at + 1) % TapAction::ALL.len()];
                                s.save();
                            },
                        )
                    } else {
                        div().id(("zone", index))
                    };
                    overlay = overlay.child(
                        cell.absolute()
                            .top(relative(y))
                            .left(relative(x))
                            .w(relative(w))
                            .h(relative(h))
                            .border_1()
                            .border_color(rgb(t.edge))
                            .bg(rgba(t.ground << 8 | 0xbd))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(heading(meaning.label(), 22.).text_color(rgb(ink))),
                    );
                }
                x += w;
            }
            y += h;
        }
        overlay.into_any_element()
    }
}
