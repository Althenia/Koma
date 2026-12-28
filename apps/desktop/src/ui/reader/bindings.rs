use super::controls::chosen;
use super::*;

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
            Jump => self.open_panel(Panel::Jump, w, cx),
            Strip => self.open_panel(Panel::Strip, w, cx),
            Options => self.open_panel(Panel::Options, w, cx),
            Tools => self.open_panel(Panel::Tools, w, cx),
            Controls => self.reader.toggle_controls(!self.reader.controls),
            Play => self.reader.play(!self.reader.automatic),
            Retry => self.retry_visible(),
            ZoomIn => self.zoom(self.reader.zoom * 1.2),
            ZoomOut => self.zoom(self.reader.zoom / 1.2),
            ResetZoom => self.zoom(1.),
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
    pub(super) fn binding_controls(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let mut area = column().gap(px(8.));
        if let Some(command) = self.reader.capture {
            let name = ReaderCommand::ALL
                .iter()
                .find(|(a, _, _)| *a == command)
                .map_or("", |(_, name, _)| *name);
            return area
                .child(heading(name, 18.))
                .child(meta("Press a key or mouse button 4 or 5. Esc cancels.", t))
                .child(self.button(
                    cx,
                    "cancel-reader-key",
                    ButtonKind::Secondary,
                    "Cancel",
                    |s, w, cx| {
                        s.close_reader_panel(w, cx);
                    },
                ))
                .into_any_element();
        }
        let fixed =
            "Fixed: arrows, Page Up / Down, Space, Home / End, Shift+F10, F11, Tab, Enter and Esc.";
        area = area.child(meta(fixed, t)).child(self.button(
            cx,
            "restore-reader-keys",
            ButtonKind::Secondary,
            "Restore default shortcuts",
            |s, _, _| {
                s.lib.reader.reset_bindings();
                s.save();
            },
        ));
        for (command, label, _) in ReaderCommand::ALL {
            let key = self.lib.reader.binding(command);
            let mut line = row().child(div().flex_1().child(label)).child(self.button(
                cx,
                format!("assign-{command:?}"),
                ButtonKind::Secondary,
                if key.is_empty() {
                    "Assign".to_string()
                } else {
                    key.to_uppercase()
                },
                move |s, w, cx| {
                    s.reader.capture = Some(command);
                    s.reader.notice.clear();
                    w.focus(&s.focus, cx);
                },
            ));
            if !key.is_empty() {
                line = line.child(self.button(
                    cx,
                    format!("clear-{command:?}"),
                    ButtonKind::Quiet,
                    "Clear key",
                    move |s, _, _| {
                        s.lib.reader.clear_binding(command);
                        s.save();
                    },
                ));
            }
            for (index, action) in self.lib.reader.side_actions.iter().enumerate() {
                if *action == Some(command) {
                    line = line.child(self.button(
                        cx,
                        format!("clear-side-{index}"),
                        ButtonKind::Quiet,
                        format!("Clear mouse {}", index + 4),
                        move |s, _, _| {
                            s.lib.reader.side_actions[index] = None;
                            s.save();
                        },
                    ));
                }
            }
            area = area.child(line);
        }
        area.into_any_element()
    }
    pub(super) fn zone_editor(&self, cx: &Context<Self>) -> AnyElement {
        let o = &self.lib.reader;
        let t = self.theme();
        let mut presets = row().flex_wrap();
        for (preset, label) in [
            (TapPreset::Classic, "Classic"),
            (TapPreset::Vertical, "Vertical"),
            (TapPreset::Custom, "Custom"),
        ] {
            presets = presets.child(self.button(
                cx,
                format!("zones-{preset:?}"),
                chosen(preset == o.preset),
                label,
                move |s, _, _| {
                    s.lib.reader.preset = preset;
                    s.save();
                },
            ));
        }
        if self.page > 0 {
            presets = presets.child(self.button(
                cx,
                "zone-preview",
                ButtonKind::Secondary,
                "Preview zones",
                |s, w, cx| s.open_panel(Panel::Guide, w, cx),
            ));
        }
        let mut area = column()
            .gap(px(8.))
            .child(heading("Tap zones", 18.))
            .child(presets);
        if o.preset == TapPreset::Custom {
            let (columns, rows) = o.grid.ratios();
            area=area.child(meta("Adjust a section by 5% at its neighbor’s expense. Select a cell to cycle its action.",t));
            for (axis, parts, names) in [
                (0, columns, ["Left", "Center", "Right"]),
                (1, rows, ["Top", "Middle", "Bottom"]),
            ] {
                let mut line = row().flex_wrap();
                for (i, part) in parts.into_iter().enumerate() {
                    let mut section = row();
                    for delta in [-5i16, 5] {
                        if delta > 0 {
                            section = section.child(meta(format!("{} {part}%", names[i]), t));
                        }
                        let mut next = parts;
                        let j = (i + 1) % 3;
                        let a = i16::from(parts[i]) + delta;
                        let b = i16::from(parts[j]) - delta;
                        if a < 10 || b < 10 {
                            continue;
                        }
                        next[i] = a as u8;
                        next[j] = b as u8;
                        section = section.child(self.icon_button(
                            cx,
                            format!("zone-size-{axis}-{i}-{delta}"),
                            if delta > 0 { Icon::Plus } else { Icon::Minus },
                            format!("{} {delta:+}%", names[i]),
                            move |s, _, _| {
                                let (c, r) = if axis == 0 {
                                    (next, rows)
                                } else {
                                    (columns, next)
                                };
                                if s.lib.reader.grid.resize(c, r) {
                                    s.save();
                                }
                            },
                        ));
                    }
                    line = line.child(section);
                }
                area = area.child(line);
            }
            for r in 0..3 {
                let mut line = row();
                for c in 0..3 {
                    let i = r * 3 + c;
                    let action = o.grid.cells[i];
                    line = line.child(div().flex_1().child(self.button(
                        cx,
                        format!("zone-{i}"),
                        ButtonKind::Secondary,
                        action.label(),
                        move |s, _, _| {
                            let actions = TapAction::ALL;
                            let pos = actions
                                .iter()
                                .position(|a| *a == action)
                                .unwrap_or_default();
                            s.lib.reader.grid.cells[i] = actions[(pos + 1) % actions.len()];
                            s.save();
                        },
                    )));
                }
                area = area.child(line);
            }
        }
        area.into_any_element()
    }
    pub(super) fn guide(&self, cx: &Context<Self>) -> AnyElement {
        let (cols, rows, cells) = self.lib.reader.zones();
        let t = self.theme();
        let mut overlay = div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(t.surface_2))
            .text_color(rgb(t.ink));
        let mut y = 0.;
        for (r, height) in rows.into_iter().enumerate() {
            let mut x = 0.;
            let h = f32::from(height) / 100.;
            for (c, width) in cols.into_iter().enumerate() {
                let w = f32::from(width) / 100.;
                if width != 0 && height != 0 {
                    overlay = overlay.child(
                        div()
                            .absolute()
                            .top(relative(y))
                            .left(relative(x))
                            .w(relative(w))
                            .h(relative(h))
                            .border_1()
                            .border_color(rgb(t.rule))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(cells[r * 3 + c].label()),
                    );
                }
                x += w;
            }
            y += h;
        }
        overlay
            .child(
                div()
                    .absolute()
                    .top(px(8.))
                    .right(px(12.))
                    .child(meta("Tap anywhere or press Esc to close", t)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    s.close_reader_panel(w, cx);
                    cx.stop_propagation();
                }),
            )
            .into_any_element()
    }
}
