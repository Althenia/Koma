use super::controls::{self, DIRECTIONS, Flag, INTERVALS};
use super::*;
use koma_desktop::options::neighbor;
use koma_desktop::resolution::SHARPENS;

const LIMITS: [u32; 13] = [
    0, 128, 256, 512, 768, 1024, 1536, 2048, 3072, 5120, 10240, 20480, 30720,
];
const SCREENS: [u32; 9] = [0, 1, 2, 3, 4, 6, 8, 12, 16];
const WIDTHS: [u32; 7] = [40, 50, 60, 70, 80, 90, 100];
const SHAPES: [ReaderShape; 3] = [
    ReaderShape::Window,
    ReaderShape::Portrait,
    ReaderShape::Landscape,
];
const TURNS: [TurnBy; 3] = [TurnBy::Image, TurnBy::Screen, TurnBy::Adaptive];
const RULES: [BarRule; 3] = [BarRule::Keep, BarRule::Show, BarRule::Hide];

impl Desk {
    pub(in crate::ui) fn reading_settings(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let o = &self.lib.reader;
        let direction = self.mode().direction();
        let turning = o.turn_by_itself;
        let double = o.double_zoom;
        let keys = self.reader.keys_open;
        let ahead = row()
            .gap(px(18.))
            .child(
                div()
                    .id("reader-online-group")
                    .aria_label(self.tr("From a site"))
                    .child(self.number(cx, "reader-online", "", &[0, 1, 2, 3, 4], |o| {
                        &mut o.preload_online
                    })),
            )
            .child(
                div()
                    .id("reader-offline-group")
                    .aria_label(self.tr("From this computer"))
                    .child(
                        self.number(cx, "reader-offline", "", &[0, 1, 2, 3, 4, 6, 8], |o| {
                            &mut o.preload_local
                        }),
                    ),
            );
        let every = row()
            .gap(px(18.))
            .child(self.number(cx, "reader-delay", " s", &INTERVALS, |o| &mut o.seconds))
            .child(self.switch(
                cx,
                "reader-turn-by-itself",
                "Turn by itself",
                turning,
                move |s, _, _| {
                    s.lib.reader.turn_by_itself = !turning;
                    s.save();
                },
            ));
        let mut page = column()
            .child(self.flow_row(cx))
            .child(setting_row(
                "Direction",
                "",
                self.choices(
                    cx,
                    "reader-direction-setting",
                    &["Right to left", "Left to right", "Down"],
                    DIRECTIONS
                        .iter()
                        .position(|d| d.0 == direction)
                        .unwrap_or(0),
                    |s, i, _, _| s.set_direction(DIRECTIONS[i].0),
                ),
                t,
            ))
            .children(self.fit_row(cx))
            .child(setting_row(
                "Recognize long strips",
                "They scroll instead of turning",
                self.switch(
                    cx,
                    "reader-auto-webtoon",
                    "Recognize long strips",
                    o.auto_webtoon,
                    |s, _, _| {
                        s.lib.reader.auto_webtoon = !s.lib.reader.auto_webtoon;
                        s.reader.webtoon =
                            s.active.as_ref().is_some_and(|g| s.lib.reader.webtoon(g));
                        s.reader.reset_position();
                        s.save();
                    },
                ),
                t,
            ))
            .child(setting_row(
                "Load ahead",
                "Pages from a site and from this computer",
                ahead.into_any_element(),
                t,
            ))
            .child(setting_row(
                "Turn by itself every",
                "",
                every.into_any_element(),
                t,
            ))
            .child(
                self.flag_row(cx, "reader-auto-next", "Go on with the next book", |o| {
                    &mut o.auto_next
                }),
            )
            .child(setting_row(
                "Double-click",
                "",
                self.pick(
                    cx,
                    "reader-double",
                    "Double-click",
                    vec![
                        ("double-zoom".into(), self.tr("Zoom to 200%").to_string()),
                        ("double-nothing".into(), self.tr("Nothing").to_string()),
                    ],
                    usize::from(!double),
                    |s, i, _, _| {
                        s.lib.reader.double_zoom = i == 0;
                        s.save();
                    },
                ),
                t,
            ))
            .child(setting_row(
                "Keys and tap areas",
                "",
                self.button(
                    cx,
                    "reader-keys-open",
                    ButtonKind::Secondary,
                    if keys { "Close" } else { "Open" },
                    move |s, _, _| {
                        s.reader.keys_open = !keys;
                        s.reader.capture = None;
                        s.reader.notice.clear();
                    },
                ),
                t,
            ));
        if keys {
            page = page.child(self.zone_rows(cx)).child(self.key_rows(cx));
            if !self.reader.notice.is_empty() {
                page = page.child(told(self.reader.notice.clone(), t));
            }
        }
        let shape = self.choices(
            cx,
            "reader-shape",
            &["Window shape", "Portrait", "Landscape"],
            SHAPES.iter().position(|kind| *kind == o.shape).unwrap_or(0),
            |s, i, _, _| {
                s.lib.reader.shape = SHAPES[i];
                s.reader.reset_position();
                s.save();
            },
        );
        page = page
            .child(section_title("Pages and layout", t))
            .child(setting_row("Use layout for", "", shape, t));
        let flags: [(&str, &str, Flag); 15] = [
            ("reader-orientation", "Separate portrait layout", |o| {
                &mut o.by_orientation
            }),
            ("reader-per-shape-width", "Separate widths", |o| {
                &mut o.separate_widths
            }),
            ("reader-solo", "Cover stands alone", |o| &mut o.first_alone),
            ("reader-enlarge", "Enlarge small images", |o| {
                &mut o.auto_enlarge
            }),
            ("reader-auto-scroll", "Auto-scroll instead of turns", |o| {
                &mut o.auto_scroll
            }),
            ("reader-turn-fade", "Animate turns", |o| {
                &mut o.page_animation
            }),
            ("reader-drag-zoom", "Double-tap and drag zoom", |o| {
                &mut o.drag_zoom
            }),
            ("reader-suppress", "Ignore taps while scrolling", |o| {
                &mut o.suppress_taps
            }),
            ("reader-immersion", "Hide controls", |o| &mut o.immersive),
            ("reader-bottom-menu", "Both bars at bottom", |o| {
                &mut o.bottom_menu
            }),
            ("reader-position-number", "Page number", |o| {
                &mut o.show_position
            }),
            ("reader-awake", "Keep the screen on", |o| &mut o.keep_awake),
            ("reader-invert-wheel", "Reverse wheel", |o| {
                &mut o.invert_wheel
            }),
            ("reader-mouse-side", "Mouse side buttons", |o| {
                &mut o.side_buttons
            }),
            ("reader-letters", "Turn with A and D", |o| {
                &mut o.letter_turns
            }),
        ];
        for (id, label, field) in flags {
            page = page.child(self.flag_row(cx, id, label, field));
        }
        let turn_by = self.choices(
            cx,
            "reader-turn",
            &["Image", "Screen", "Adaptive"],
            TURNS
                .iter()
                .position(|kind| *kind == o.turn_by)
                .unwrap_or(0),
            |s, i, _, _| {
                s.lib.reader.turn_by = TURNS[i];
                s.save();
            },
        );
        page = page.child(setting_row("Turn by", "", turn_by, t));
        let numbers: [(&str, &str, &str, &'static [u32], controls::Field); 9] = [
            (
                "reader-gap",
                "Space between pages",
                "",
                &[0, 4, 8, 12, 16, 24, 32],
                |o| &mut o.space,
            ),
            (
                "reader-light",
                "Brightness",
                "%",
                &[25, 40, 55, 70, 85, 100],
                |o| &mut o.brightness,
            ),
            ("reader-global-width", "Global width", "%", &WIDTHS, |o| {
                &mut o.global_width
            }),
            ("reader-portrait", "Portrait width", "%", &WIDTHS, |o| {
                &mut o.portrait_width
            }),
            ("reader-landscape", "Landscape width", "%", &WIDTHS, |o| {
                &mut o.landscape_width
            }),
            (
                "reader-speed",
                "Wheel speed",
                "%",
                &[25, 50, 75, 100, 125, 150, 200],
                |o| &mut o.wheel,
            ),
            (
                "reader-edge-width",
                "Gesture edge",
                " px",
                &[0, 8, 16, 24, 32, 48, 64],
                |o| &mut o.edge_width,
            ),
            (
                "reader-online-distance",
                "Screens loaded ahead from a site",
                "",
                &SCREENS,
                |o| &mut o.online_screens,
            ),
            (
                "reader-local-distance",
                "Screens loaded ahead from this computer",
                "",
                &SCREENS,
                |o| &mut o.local_screens,
            ),
        ];
        for (id, label, unit, values, field) in numbers {
            page = page.child(self.count_row(cx, id, label, unit, values, field));
        }
        let limit = o.limit.max_kib;
        let size = self.stepper(
            cx,
            "reader-limit",
            if limit == 0 {
                self.tr("Off").to_owned()
            } else {
                format!("{limit} KiB")
            },
            move |s, delta, _, _| {
                s.lib.reader.limit.max_kib = neighbor(&LIMITS, limit, delta) as _;
                s.save();
            },
        );
        page = page.child(setting_row("Size limit", "", size, t));
        for (up, text, rule) in [
            (true, "Scroll up · bottom bar", o.scroll_up),
            (false, "Scroll down · bottom bar", o.scroll_down),
        ] {
            let control = self.choices(
                cx,
                if up {
                    "reader-scroll-up"
                } else {
                    "reader-scroll-down"
                },
                &["Unchanged", "Show", "Hide"],
                RULES.iter().position(|kind| *kind == rule).unwrap_or(0),
                move |s, i, _, _| {
                    if up {
                        s.lib.reader.scroll_up = RULES[i];
                    } else {
                        s.lib.reader.scroll_down = RULES[i];
                    }
                    s.save();
                },
            );
            page = page.child(setting_row(text, "", control, t));
        }
        if SHARPENS {
            page = page
                .child(section_title("A sharper picture", t))
                .child(self.sharpening_rows(cx));
        }
        page
    }
}
