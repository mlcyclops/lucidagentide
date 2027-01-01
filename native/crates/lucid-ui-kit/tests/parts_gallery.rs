// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Every kit part in every state, in Lucid Dark, Lucid Light and Evergreen (seasonal). The same sheets drawn
//! by the old app's CSS come from `native/fixtures/lucid-ui-kit/parts/ref.ts`; positions match it.

use egui::{Context, Id, Rect, Ui, UiBuilder, Vec2, pos2, vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, OsThreshold, SnapshotOptions, SnapshotResults};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::look::{State, enable, look};
use lucid_ui_kit::parts::{self, *};
use lucid_ui_kit::theme::{Palette, apply, palette};
use lucid_ui_kit::type_scale as ts;
use lucid_ui_kit::widgets::{Popover, ToastAction, ToastOpts, ToastStack, ToastTone};

const THEMES: [&str; 3] = ["lucid-dark", "lucid-light", "evergreen"];
const COL: f32 = 150.0;
const LABEL: f32 = 110.0;
const HEAD: f32 = 28.0;
/// Width of a cell's part, where the part takes the room it gets.
const CELL: f32 = 134.0;

type Cell = fn(&mut Ui);

fn b(ui: &mut Ui, label: &str, kind: ButtonKind) {
    ui.add(Button::new(label).kind(kind));
}

fn ib(ui: &mut Ui, icon: &str, kind: IconButtonKind) {
    ui.add(IconButton::new(icon, icon).kind(kind));
}

/// Id, row height, cell. Keep in step with ROWS in ref.ts.
const ROWS: &[(&str, f32, Cell)] = &[
    ("button", 36.0, |ui| {
        ui.add(Button::new("Refresh").icon("refresh"));
    }),
    ("ok", 36.0, |ui| b(ui, "Approve", ButtonKind::Ok)),
    ("danger", 36.0, |ui| {
        ui.add(Button::new("Delete").icon("trash").kind(ButtonKind::Danger));
    }),
    ("warn", 36.0, |ui| b(ui, "Sign in", ButtonKind::Warn)),
    ("armed", 36.0, |ui| {
        b(ui, "Really delete", ButtonKind::Armed);
    }),
    ("large", 38.0, |ui| b(ui, "Not now", ButtonKind::Large)),
    ("primary", 38.0, |ui| b(ui, "Allow", ButtonKind::Primary)),
    ("refuse", 38.0, |ui| b(ui, "Deny", ButtonKind::Refuse)),
    ("outline", 38.0, |ui| b(ui, "Skip", ButtonKind::Outline)),
    ("link", 32.0, |ui| b(ui, "Open the guide", ButtonKind::Link)),
    ("ghost", 40.0, |ui| ib(ui, "close", IconButtonKind::Ghost)),
    ("boxed", 36.0, |ui| ib(ui, "refresh", IconButtonKind::Boxed)),
    ("small", 36.0, |ui| ib(ui, "plus", IconButtonKind::Small)),
    ("window", 36.0, |ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        ib(ui, "minus", IconButtonKind::Window);
        ib(ui, "close", IconButtonKind::WindowClose);
    }),
    ("rail", 54.0, |ui| {
        ui.add_space(12.0);
        ui.add(
            IconButton::new("shield", "Security")
                .kind(IconButtonKind::Rail)
                .count(3),
        );
    }),
    ("send", 50.0, |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ib(ui, "send", IconButtonKind::Send);
        ib(ui, "square", IconButtonKind::Stop);
    }),
    ("pill", 40.0, |ui| {
        ui.add(PillButton::new("Persona").icon("user"));
    }),
    ("model", 40.0, |ui| {
        ui.add(PillButton::new("GPT-5.5").live());
    }),
    ("seg", 42.0, |ui| {
        segmented(ui, "Mode", &mut 9, &["Plan", "Act"]);
    }),
    ("tabs", 56.0, |ui| {
        let tabs = [Tab::new("Sec").icon("shield").tone(Tone::Accent)];
        tab_strip(ui, "Inspector", &mut 9, &tabs);
    }),
    ("input", 48.0, |ui| {
        ui.add(TextInput::new(&mut "sk-local-0042".to_owned(), "Key"));
    }),
    ("hint", 48.0, |ui| {
        ui.add(TextInput::new(&mut String::new(), "New key").hint("Paste a key"));
    }),
    ("search", 50.0, |ui| {
        ui.add(SearchInput::new(
            &mut String::new(),
            "Search models",
            "Search",
        ));
    }),
    ("option", 52.0, |ui| {
        ui.add(ListRow::new("Sonnet 5").trailing("id0"));
    }),
    ("session", 72.0, |ui| {
        let row = ListRow::new("Fix the parser and more").kind(RowKind::Session);
        ui.add(row.detail("Opus", "3 turns"));
    }),
    ("palette", 52.0, |ui| {
        let row = ListRow::new("Settings").kind(RowKind::Palette);
        ui.add(row.icon("search").trailing("K"));
    }),
    ("file", 48.0, |ui| {
        ui.add(ListRow::new("src").kind(RowKind::File).icon("folder"));
    }),
    ("menu", 42.0, |ui| {
        menu_item(ui, true, "Copy", "Ctrl+C");
    }),
];

/// `add` in a child of `ui` at `(x, y)`, `width` wide.
fn at<R>(ui: &mut Ui, x: f32, y: f32, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let rect = Rect::from_min_size(pos2(x, y), vec2(width, 600.0));
    let layout = egui::Layout::top_down(egui::Align::Min);
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    child.spacing_mut().item_spacing = Vec2::ZERO;
    add(&mut child)
}

fn row<R>(ui: &mut Ui, gap: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.spacing_mut().item_spacing.x = gap;
    ui.horizontal(add).inner
}

fn caption(ui: &Ui, x: f32, y: f32, text: &str) {
    let color = look(ui.ctx()).txt_4;
    let g = ts::MICRO.one_line(ui.ctx(), text, color, COL);
    ui.painter().galley(pos2(x, y), g, color);
}

/// The app's window ground, then `add` over it.
fn page(ui: &mut Ui, theme: &'static Palette, add: impl FnOnce(&mut Ui)) {
    enable(ui.ctx());
    apply(ui.ctx(), theme);
    let rect = ui.ctx().content_rect();
    look(ui.ctx()).body.rest.paint(ui.painter(), rect);
    add(ui);
}

fn behind(ui: &mut Ui) {
    let color = look(ui.ctx()).txt_2;
    for i in 0..14_u8 {
        at(ui, 24.0, 20.0 + 36.0 * f32::from(i), 400.0, |ui| {
            ts::ROW.label(ui, &format!("Line {} of the page behind.", i + 1), color)
        });
    }
}

/// Renders one sheet in each theme, audits its boxes and compares the picture.
fn sheet(name: &str, size: Vec2, check: Audit, build: impl Fn(&mut Ui) + Copy + 'static) {
    let mut results = SnapshotResults::new();
    for theme in THEMES {
        let p = palette(theme).expect("a theme of styles.css");
        let mut h = Harness::builder()
            .with_size(size)
            .build_ui(move |ui| page(ui, p, build));
        h.run();
        if check == Audit::Boxes {
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{name} {theme}: {report:?}");
        }
        shoot(&mut h, &format!("KIT-{name}-{theme}"));
        results.extend(h.take_snapshot_results());
    }
}

/// Whether the box audit applies: a sheet that packs parts closer than any screen does skips it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Audit {
    Boxes,
    Skip,
}

fn shoot<S>(h: &mut Harness<'_, S>, name: &str) {
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    let mut options = SnapshotOptions::new().output_path(out);
    if name == "KIT-floating-lucid-light" {
        // Shadows over translucent cards over a gradient: WARP's rounding adds up. Measured on
        // windows-latest: 101 pixels over the usual 5.0, none over 10.0 (4 of 255 grey levels).
        options = options.threshold(OsThreshold::<f32>::default().windows(10.0));
    }
    h.snapshot_options(name, &options);
}

#[test]
fn states_sheet() {
    let height = HEAD + ROWS.iter().map(|r| r.1).sum::<f32>() + 8.0;
    sheet(
        "states",
        vec2(LABEL + 6.0 * COL, height),
        Audit::Skip,
        |ui| {
            for (state, x) in State::ALL.iter().zip(0_u8..) {
                caption(ui, LABEL + COL * f32::from(x), 6.0, &format!("{state:?}"));
            }
            let mut y = HEAD;
            for (id, h, cell) in ROWS {
                caption(ui, 12.0, y + 10.0, id);
                for (state, x) in State::ALL.into_iter().zip(0_u8..) {
                    force_state(ui.ctx(), Some(state));
                    let left = LABEL + COL * f32::from(x);
                    let rect = Rect::from_min_size(pos2(left, y + 6.0), vec2(CELL, *h));
                    let layout = egui::Layout::left_to_right(egui::Align::Min);
                    let salt = (*id, x);
                    let mut ui =
                        ui.new_child(UiBuilder::new().id_salt(salt).max_rect(rect).layout(layout));
                    // Stock egui inside a part dims with its `Ui`.
                    if state == State::Disabled {
                        ui.disable();
                    }
                    cell(&mut ui);
                }
                y += h;
            }
            force_state(ui.ctx(), None);
        },
    );
}

const PILLS: [(&str, Tone); 5] = [
    ("Trusted", Tone::Green),
    ("Untrusted", Tone::Blue),
    ("Suspicious", Tone::Amber),
    ("Quarantined", Tone::Red),
    ("Low", Tone::Neutral),
];

const BADGES: [(&str, Tone); 6] = [
    ("Connected", Tone::Green),
    ("2 keys", Tone::Cyan),
    ("Not set", Tone::Neutral),
    ("Rotate", Tone::Amber),
    ("Expired", Tone::Red),
    ("Work", Tone::Accent),
];

fn labels(ui: &mut Ui) {
    at(ui, 20.0, 20.0, 400.0, |ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(9.0);
        for pair in [
            [
                ("3", "Quarantined", Tone::Red),
                ("12", "Awaiting review", Tone::Amber),
            ],
            [
                ("1,204", "Findings", Tone::Cyan),
                ("0", "Leaks", Tone::Green),
            ],
        ] {
            row(ui, 9.0, |ui| {
                for (n, l, tone) in pair {
                    stat_chip(ui, n, l, tone, 195.5);
                }
            });
        }
    });
    at(ui, 20.0, 176.0, 400.0, |ui| {
        row(ui, 7.0, |ui| {
            fact(ui, "events", "1,204");
            fact(ui, "sinks", "duckdb");
        });
    });
    at(ui, 20.0, 216.0, 400.0, |ui| {
        row(ui, 7.0, |ui| PILLS.map(|(t, tone)| pill(ui, t, tone)));
    });
    at(ui, 20.0, 250.0, 400.0, |ui| {
        row(ui, 7.0, |ui| BADGES.map(|(t, tone)| badge(ui, t, tone)));
    });
}

fn notes(ui: &mut Ui) {
    for (y, tone, icon, text) in [
        (
            288.0,
            NoteTone::Plain,
            "shield",
            "Keys stay on this machine, sealed in the vault. LUCID never writes one to a log, a prompt or a crash report.",
        ),
        (
            372.0,
            NoteTone::Ok,
            "check",
            "Every request to this provider goes through the gate.",
        ),
        (
            428.0,
            NoteTone::Warn,
            "alertBadge",
            "This key is 180 days old. Rotate it at the provider.",
        ),
    ] {
        at(ui, 20.0, y, 400.0, |ui| note(ui, tone, icon, text));
    }
    at(ui, 20.0, 490.0, 400.0, |ui| {
        empty_state(
            ui,
            "No sessions yet. Start one with the plus button above the list.",
        )
    });
}

fn type_specimen(ui: &mut Ui) {
    let (txt, code) = (look(ui.ctx()).txt, "let port = 8080; // 0O 1lI");
    for (style, text) in [
        (ts::FIGURE, "1,204.50 0O"),
        (ts::TITLE, "Title 17 / 650"),
        (
            ts::BODY,
            "Body 15 / 400. The quick brown fox jumps over 13 lazy dogs.",
        ),
        (ts::PANEL_TITLE, "Panel title 14 / 600"),
        (ts::ROW_TITLE, "Row title 13 / 550"),
        (
            ts::NOTE,
            "Note 12.5 / 400, wraps at the measure it is given.",
        ),
        (ts::LABEL, "Label 11.5 / 400"),
        (ts::LABEL.tabular(), "Tabular 11:11 vs 08:48"),
        (ts::OVERLINE, "Sessions"),
        (ts::CODE, code),
    ] {
        style.label(ui, text, txt);
        ui.add_space(6.0);
    }
}

#[test]
fn surfaces_sheet() {
    sheet("surfaces", vec2(900.0, 640.0), Audit::Boxes, |ui| {
        labels(ui);
        notes(ui);
        let l = look(ui.ctx());
        at(ui, 460.0, 20.0, 400.0, |ui| {
            section(ui, "Prompt cache", "3", &mut true, |ui| {
                ts::SMALL.label(ui, "Hit rate over the last ten turns.", l.txt_2)
            })
        });
        at(ui, 460.0, 110.0, 400.0, |ui| {
            section(ui, "Network diagnostics", "12", &mut false, |_| ())
        });
        at(ui, 460.0, 170.0, 400.0, |ui| {
            card(ui, |ui| {
                ts::ROW_LARGE.weight(600.0).line_label(ui, "OpenAI", l.txt);
                ui.add_space(10.0);
                ui.add(TextInput::new(&mut String::new(), "OpenAI key").hint("Paste a key"));
            })
        });
        at(ui, 460.0, 290.0, 400.0, type_specimen);
    });
}

fn toasts() -> ToastStack {
    let mut s = ToastStack::default();
    s.push(
        ToastOpts::new("Sign-in failed", "The provider refused the code.")
            .tone(ToastTone::Danger)
            .action(ToastAction::new("Try again")),
    );
    s.push(
        ToastOpts::new(
            "Key saved",
            "OpenAI is ready. The key is sealed in the vault.",
        )
        .timeout(9000.0),
    );
    s
}

#[test]
fn floating_sheet() {
    let mut results = SnapshotResults::new();
    for theme in THEMES {
        let p = palette(theme).expect("a theme of styles.css");
        let mut h = Harness::builder()
            .with_size(vec2(880.0, 560.0))
            .build_ui_state(
                move |ui, stack: &mut ToastStack| {
                    page(ui, p, |ui| {
                        at(ui, 30.0, 30.0, 172.0, |ui| {
                            menu_surface(ui, |ui| {
                                menu_item(ui, false, "Cut", "Ctrl+X");
                                menu_item(ui, true, "Copy", "Ctrl+C");
                                menu_item(ui, true, "Paste", "Ctrl+V");
                                menu_item(ui, true, "Select all", "Ctrl+A");
                            });
                        });
                        let ctx = ui.ctx().clone();
                        let anchor = Rect::from_min_size(pos2(260.0, 10.0), vec2(200.0, 12.0));
                        let l = look(&ctx);
                        Popover::new("gallery-popover").width(200.0).show(
                            &ctx,
                            anchor,
                            &mut true,
                            |ui| ts::ROW.line_label(ui, "Pick a model", l.txt),
                        );
                        let dock = Rect::from_min_size(pos2(30.0, 220.0), vec2(380.0, 240.0));
                        Dock::new(Id::unique("gallery-dock"), "layers", "Fleet", dock).show(
                            &ctx,
                            &mut true,
                            |ui| ts::SMALL.line_label(ui, "Three lanes are running.", l.txt_2),
                        );
                        stack.show(&ctx, p);
                    });
                },
                toasts(),
            );
        // Toasts count down, so the clock never settles.
        h.run_steps(4);
        for text in ["Key saved", "The key is sealed in the vault"] {
            assert!(
                h.query_all_by_label_contains(text).next().is_some(),
                "{theme}: a screen reader cannot read {text:?}"
            );
        }
        // The pointer on the front toast opens the stack into a column.
        h.hover_at(pos2(700.0, 80.0));
        h.run_steps(8);
        shoot(&mut h, &format!("KIT-floating-{theme}"));
        results.extend(h.take_snapshot_results());
    }
}

#[test]
fn tip_shows_above_its_button_on_hover() {
    let mut results = SnapshotResults::new();
    for theme in THEMES {
        let p = palette(theme).expect("a theme of styles.css");
        let mut h = Harness::builder()
            .with_size(vec2(360.0, 170.0))
            .build_ui(move |ui| {
                page(ui, p, |ui| {
                    // Wider than a rail button, so the tip goes above it.
                    at(ui, 140.0, 110.0, 80.0, |ui| {
                        let tip = "New session|Start a fresh conversation in this workspace.";
                        ui.add(IconButton::new("plus", tip).kind(IconButtonKind::Small))
                    });
                });
            });
        h.run();
        h.get_by_label("New session").hover();
        h.run_steps(60);
        assert!(
            h.query_by_label_contains("Start a fresh conversation")
                .is_some(),
            "{theme}: no tip"
        );
        shoot(&mut h, &format!("KIT-tip-{theme}"));
        results.extend(h.take_snapshot_results());
    }
}

fn vault_dialog(ctx: &Context, open: &mut bool) {
    Dialog::new(Id::unique("gallery-dialog"), "Unlock the vault").show(ctx, open, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        dialog_header(
            ui,
            "shield",
            "Unlock the vault",
            "Your passphrase opens the keys for this session. LUCID forgets it when you quit.",
        );
        let mut value = String::new();
        ui.add(
            TextInput::new(&mut value, "Passphrase")
                .hint("Passphrase")
                .secret(),
        );
        dialog_actions(
            ui,
            [
                Button::new("Cancel"),
                Button::new("Unlock").kind(ButtonKind::Ok),
            ],
        );
    });
}

#[test]
fn dialog_sheet() {
    sheet("dialog", vec2(760.0, 480.0), Audit::Boxes, |ui| {
        behind(ui);
        vault_dialog(ui.ctx(), &mut true);
    });
}

fn settings_drawer(ctx: &Context, open: &mut bool) {
    Drawer::new(Id::unique("gallery-drawer"), "sliders", "Settings").show(ctx, open, |ui| {
        let color = look(ui.ctx()).txt;
        card(ui, |ui| {
            ts::ROW_LARGE
                .weight(600.0)
                .line_label(ui, "Appearance", color)
        })
    });
}

#[test]
fn drawer_sheet() {
    sheet("drawer", vec2(900.0, 420.0), Audit::Boxes, |ui| {
        behind(ui);
        settings_drawer(ui.ctx(), &mut true);
    });
}

#[test]
fn escape_closes_the_dialog_and_the_drawer() {
    let shows: [fn(&Context, &mut bool); 2] = [vault_dialog, settings_drawer];
    for show in shows {
        let mut h = Harness::builder()
            .with_size(vec2(760.0, 480.0))
            .build_ui_state(
                move |ui, open: &mut bool| {
                    page(ui, palette("lucid-dark").expect("lucid-dark"), |ui| {
                        show(ui.ctx(), open);
                    });
                },
                true,
            );
        h.run();
        assert!(*h.state(), "opens");
        h.key_press(egui::Key::Escape);
        h.run();
        assert!(!*h.state(), "Escape closes it");
    }
}

#[test]
fn real_input_picks_a_segment_and_the_arrow_keys_move_it() {
    let mut h = Harness::builder()
        .with_size(vec2(300.0, 80.0))
        .build_ui_state(
            |ui, index: &mut usize| {
                page(ui, palette("lucid-dark").expect("lucid-dark"), |ui| {
                    segmented(ui, "Mode", index, &["Plan", "Act", "Auto"]);
                });
            },
            0,
        );
    h.run();
    h.get_by_label("Act").click();
    h.run();
    assert_eq!(*h.state(), 1);
    h.get_by_label("Act").focus();
    h.run();
    h.key_press(egui::Key::ArrowRight);
    h.run();
    assert_eq!(*h.state(), 2);
    h.key_press(egui::Key::ArrowRight);
    h.run();
    assert_eq!(*h.state(), 0, "wraps around");
}

#[test]
fn the_arrow_keys_stay_inside_a_segmented_that_lost_choices() {
    for key in [egui::Key::ArrowLeft, egui::Key::ArrowRight] {
        // The fourth of four is chosen, then two are left.
        let mut h = Harness::builder()
            .with_size(vec2(400.0, 80.0))
            .build_ui_state(
                |ui, (index, n): &mut (usize, usize)| {
                    page(ui, palette("lucid-dark").expect("lucid-dark"), |ui| {
                        segmented(ui, "Mode", index, &["Plan", "Act", "Auto", "Ask"][..*n]);
                    });
                },
                (3, 4),
            );
        h.run();
        h.state_mut().1 = 2;
        h.run();
        h.get_by_label("Act").focus();
        h.run();
        h.key_press(key);
        h.run();
        assert_eq!(h.state().0, 0, "{key:?} from the last of two");
    }
}

#[test]
fn a_long_label_stays_on_one_line_inside_its_button() {
    let mut h = Harness::builder()
        .with_size(vec2(160.0, 60.0))
        .build_ui(|ui| {
            page(ui, palette("lucid-dark").expect("lucid-dark"), |ui| {
                ui.add(Button::new(
                    "A label far too long for the room it was given",
                ));
            });
        });
    h.run();
    let rect = h.get_by_label_contains("A label far too long").rect();
    assert!((rect.height() - 24.0).abs() < 0.5, "one line: {rect:?}");
    assert!(rect.right() <= 160.0, "inside the window: {rect:?}");
}

#[test]
fn without_the_look_a_part_still_draws() {
    // An area can move to the parts before the app turns the look on.
    let mut h = Harness::builder()
        .with_size(vec2(200.0, 60.0))
        .build_ui(|ui| {
            apply(ui.ctx(), palette("lucid-dark").expect("lucid-dark"));
            ui.add(Button::new("Save"));
            parts::count_badge(ui, "3");
        });
    h.run();
    h.get_by_label("Save");
}
