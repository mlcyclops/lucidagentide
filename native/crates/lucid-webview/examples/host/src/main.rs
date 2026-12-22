// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Spike host: `wry` child views inside an eframe window, positioned over egui panels.
//! Scripted timeline; every observation is one `EV <secs> <what>` line on stdout.
//! Env: `MODE=child|window` (child view, or the borderless-window fallback),
//! `COVER=hide|mask|ignore` (what to do where egui paints over a view), `BASE` (page server URL).

use std::time::Instant;

use eframe::egui;
use gtk::prelude::*;
use lucid_webview::geom::{Rect, visible_bounds};
use lucid_webview::message::{self, BRIDGE_SCRIPT};
use lucid_webview::nav::{NavDecision, NavGate};
use lucid_webview::sandbox::{
    PLUGIN_FRAME_SANDBOX, PREVIEW_SANDBOX, Sandbox, TRAINER_SANDBOX, VIZ_ARTIFACT_SANDBOX,
};
use std::rc::Rc;
use wry::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
use wry::{NewWindowResponse, WebView, WebViewBuilder, WebViewBuilderExtUnix, WebViewExtUnix};

static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
fn ev(msg: &str) {
    println!(
        "EV {:.3} {msg}",
        T0.get_or_init(Instant::now).elapsed().as_secs_f64()
    );
}

fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        })
        .unwrap_or(0)
}

/// (id, sandbox attr, background, writes storage). B and D reload at 3 s to read what A and C wrote.
const VIEWS: [(&str, &str, &str, bool); 6] = [
    ("A", PREVIEW_SANDBOX, "#7a2b8c", true),
    ("B", PREVIEW_SANDBOX, "#2b6f8c", false),
    ("C", PLUGIN_FRAME_SANDBOX, "#2b8c4a", true),
    ("D", PLUGIN_FRAME_SANDBOX, "#2b7a8c", false),
    ("E", VIZ_ARTIFACT_SANDBOX, "#8c6a2b", false),
    ("F", TRAINER_SANDBOX, "#8c2b3a", false),
];

struct View {
    id: &'static str,
    web: WebView,
    shell: Option<gtk::Window>,
    shown: bool,
    holes: usize,
    gate: Rc<NavGate>,
    url: String,
}

struct App {
    views: Vec<View>,
    window_mode: bool,
    base: String,
    text: String,
    scrolled: bool,
    step: u8,
    created: bool,
    shared: Option<wry::WebContext>,
    cover: Cover,
}

fn build<'a>(
    ctx: Option<&'a mut wry::WebContext>,
    gate: &Rc<NavGate>,
    url: &str,
    id: &'static str,
    attr: &str,
) -> WebViewBuilder<'a> {
    let sb = Sandbox::parse(attr);
    let (policy, p2, p3) = (Rc::clone(gate), Rc::clone(gate), Rc::clone(gate));
    gate.host_load(url);
    ctx.map_or_else(WebViewBuilder::new, WebViewBuilder::new_with_web_context)
        .with_url(url)
        .with_incognito(sb.ephemeral_storage())
        .with_initialization_script(BRIDGE_SCRIPT)
        // Every frame, so an iframe the page makes cannot escape the sandbox shims.
        .with_initialization_script_for_main_only(sb.init_script(), false)
        .with_navigation_handler(move |to| {
            let d = policy.navigate(&to);
            ev(&format!("nav {id} {to} -> {d:?}"));
            d == NavDecision::Allow
        })
        .with_on_page_load_handler(move |event, _| {
            if matches!(event, wry::PageLoadEvent::Started) {
                p3.committed();
            }
        })
        .with_new_window_req_handler(move |to, _| {
            ev(&format!("new-window {id} {to} -> {:?}", p2.new_window(&to)));
            NewWindowResponse::Deny
        })
        .with_download_started_handler(move |u, _| {
            ev(&format!("download {id} {u}"));
            !sb.block_downloads()
        })
        .with_ipc_handler(move |req| match message::parse(req.body()) {
            Ok(m) => ev(&format!(
                "ipc {id} {} {}",
                m.kind,
                serde_json::Value::Object(m.fields)
            )),
            Err(e) => ev(&format!("ipc {id} rejected: {e}")),
        })
}

impl App {
    fn create(&mut self, frame: &eframe::Frame) {
        let n = std::env::var("N")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(VIEWS.len());
        for (id, attr, bg, write) in VIEWS.into_iter().take(n) {
            let before = rss_kb();
            let created = Instant::now();
            // Views that keep their origin (allow-same-origin) share one persistent store, as one
            // Electron session partition does; the others are incognito (one ephemeral store each).
            let shared =
                !Sandbox::parse(attr).ephemeral_storage() && std::env::var("SHARED").is_ok();
            let ctx = self.shared.get_or_insert_with(|| {
                wry::WebContext::new(Some(std::env::temp_dir().join("lucid-webview-spike")))
            });
            let url = format!(
                "{}/page.html?id={id}&bg=%23{}{}",
                self.base,
                &bg[1..],
                if write { "&write=1" } else { "" }
            );
            let gate = Rc::new(if attr == PLUGIN_FRAME_SANDBOX {
                NavGate::new().with_plugin_self_navigation()
            } else {
                NavGate::new()
            });
            let b = build(shared.then_some(ctx), &gate, &url, id, attr).with_bounds(wry::Rect {
                position: LogicalPosition::new(0, 0).into(),
                size: LogicalSize::new(10, 10).into(),
            });
            let (web, shell) = if self.window_mode {
                let w = gtk::Window::new(gtk::WindowType::Popup);
                w.set_decorated(false);
                w.set_default_size(10, 10);
                let bx = gtk::Box::new(gtk::Orientation::Vertical, 0);
                w.add(&bx);
                let web = b.build_gtk(&bx);
                w.show_all();
                (web, Some(w))
            } else {
                (b.build_as_child(frame), None)
            };
            match web {
                Ok(web) => {
                    use webkit2gtk::{SettingsExt, WebViewExt};
                    let sb = Sandbox::parse(attr);
                    if !sb.javascript()
                        && let Some(s) = WebViewExt::settings(&web.webview())
                    {
                        s.set_enable_javascript(false);
                    }
                    if sb.block_dialogs() {
                        // Native first line: claim every alert/confirm/prompt and show nothing.
                        web.webview().connect_script_dialog(move |_, _| {
                            ev(&format!("dialog-dropped {id}"));
                            true
                        });
                    }
                    ev(&format!(
                        "created {id} build_ms={} rss_delta_kb={}",
                        created.elapsed().as_millis(),
                        rss_kb().saturating_sub(before)
                    ));
                    self.views.push(View {
                        id,
                        web,
                        shell,
                        shown: false,
                        holes: 0,
                        gate,
                        url,
                    });
                }
                Err(e) => ev(&format!("create-failed {id} {e}")),
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        while gtk::events_pending() {
            gtk::main_iteration_do(false);
        }
        let t = T0.get_or_init(Instant::now).elapsed().as_secs_f32();
        if self.step == 0 && !self.created && t > 0.5 {
            self.created = true;
            self.create(frame);
        }
        egui::Panel::left("side").show(ui, |ui| {
            ui.heading("egui side panel");
            if ui.text_edit_singleline(&mut self.text).changed() {
                ev(&format!("egui-text {:?}", self.text));
            }
        });
        egui::CentralPanel::default().show(ui, |ui| {
            let mut sa = egui::ScrollArea::vertical();
            if (12.5..13.5).contains(&t) && !self.scrolled {
                sa = sa.vertical_scroll_offset(220.0);
                self.scrolled = true;
                ev("scroll 220");
            }
            sa.show(ui, |ui| {
                ui.label("egui label above the views");
                for row in 0..2_usize {
                    ui.horizontal(|ui| {
                        for col in 0..3 {
                            let id = egui::Id::unique(("view", row * 3 + col));
                            ui.add(
                                egui::EmbeddedView::new(id)
                                    .above()
                                    .size(egui::vec2(220.0, 200.0)),
                            );
                        }
                    });
                    ui.label(format!("egui row {row} end"));
                }
                ui.add_space(400.0);
            });
        });
        if (8.0..12.0).contains(&t) {
            egui::Window::new("egui popup over view A")
                .fixed_pos(egui::pos2(380.0, 120.0))
                .show(&ctx, |ui| ui.label("If you can read this, the rule works."));
        }
        if t > 15.0 && self.step == 2 {
            self.step = 3;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(700.0, 380.0)));
        }
        if t > 3.0 && self.step == 0 {
            self.step = 1;
            for v in self.views.iter().filter(|v| matches!(v.id, "B" | "D")) {
                v.gate.host_load(&v.url);
                let _ = v.web.evaluate_script("location.reload()");
            }
            ev("reload readers");
        }
        if t > 6.0 && self.step == 1 {
            self.step = 2;
            for v in &self.views {
                let _ = v.web.evaluate_script(&message::to_page_script(
                    "probe",
                    serde_json::json!({"n": 1})
                        .as_object()
                        .cloned()
                        .unwrap_or_default(),
                ));
            }
            ev("probe sent");
        }
        if t > 24.0 && self.step == 3 {
            self.step = 4;
            ev(&format!(
                "exit rss_kb={} views={}",
                rss_kb(),
                self.views.len()
            ));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint();
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        let ppp = ctx.pixels_per_point();
        let origin = ctx
            .input(|i| i.viewport().inner_rect)
            .map_or(egui::Pos2::ZERO, |r| r.min);
        let rect = |r: egui::Rect| Rect {
            x: r.min.x,
            y: r.min.y,
            w: r.width(),
            h: r.height(),
        };
        for (i, v) in self.views.iter_mut().enumerate() {
            let out = output
                .platform_output
                .embedded_views
                .iter()
                .find(|o| o.id == egui::Id::unique(("view", i)));
            let b = out.and_then(|o| {
                let covers: Vec<Rect> = if self.cover == Cover::Hide {
                    o.egui_paint_areas.iter().copied().map(rect).collect()
                } else {
                    Vec::new()
                };
                visible_bounds(rect(o.visible), rect(o.visible), &covers, ppp)
            });
            if let (Some(b), Some(o)) = (b, out) {
                let size = PhysicalSize::new(b.w, b.h);
                if let Some(w) = &v.shell {
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::as_conversions,
                        reason = "spike"
                    )]
                    w.move_(b.x + (origin.x * ppp) as i32, b.y + (origin.y * ppp) as i32);
                    w.resize(b.w.try_into().unwrap_or(1), b.h.try_into().unwrap_or(1));
                    let _ = v.web.set_bounds(wry::Rect {
                        position: PhysicalPosition::new(0, 0).into(),
                        size: size.into(),
                    });
                } else {
                    let _ = v.web.set_bounds(wry::Rect {
                        position: PhysicalPosition::new(b.x, b.y).into(),
                        size: size.into(),
                    });
                }
                if self.cover == Cover::Mask {
                    mask(v, o, ppp);
                }
            }
            if b.is_some() != v.shown {
                v.shown = b.is_some();
                ev(&format!("visible {} {} {b:?}", v.id, v.shown));
                let _ = v.web.set_visible(v.shown);
                if let Some(w) = &v.shell {
                    if v.shown { w.show() } else { w.hide() }
                }
            }
        }
    }
}

/// Cut egui's paint areas out of the view's GTK toplevel with an X shape (`MODE=child COVER=mask`).
fn mask(v: &mut View, o: &egui::EmbeddedViewOutput, ppp: f32) {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::as_conversions,
        reason = "spike"
    )]
    let px = |r: egui::Rect| {
        gtk::cairo::RectangleInt::new(
            ((r.min.x - o.visible.min.x) * ppp) as i32,
            ((r.min.y - o.visible.min.y) * ppp) as i32,
            (r.width() * ppp) as i32,
            (r.height() * ppp) as i32,
        )
    };
    let region = gtk::cairo::Region::create_rectangle(&px(o.visible));
    for a in &o.egui_paint_areas {
        let _ = region.subtract_rectangle(&px(*a));
    }
    let holes = o.egui_paint_areas.len();
    if let Some(top) = v.web.webview().toplevel() {
        top.shape_combine_region(Some(&region));
        if holes != v.holes {
            ev(&format!("mask {} holes={holes}", v.id));
            v.holes = holes;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cover {
    Hide,
    Mask,
    Ignore,
}

fn main() -> eframe::Result {
    ev("start");
    gtk::init().expect("GTK init (needs an X11 or Wayland display)");
    ev(&format!(
        "gtk backend {:?}",
        gtk::gdk::Display::default().map(|d| gtk::glib::object::ObjectExt::type_(&d).name())
    ));
    let app = App {
        views: Vec::new(),
        window_mode: std::env::var("MODE").is_ok_and(|m| m == "window"),
        cover: match std::env::var("COVER").as_deref() {
            Ok("mask") => Cover::Mask,
            Ok("ignore") => Cover::Ignore,
            _ => Cover::Hide,
        },
        base: std::env::var("BASE").unwrap_or_else(|_| "http://127.0.0.1:8765".into()),
        text: String::new(),
        scrolled: false,
        step: 0,
        created: false,
        // Made after the window exists: a WebContext made before run_native crashed winit's
        // XMapRaised with GLXBadWindow on Xvfb.
        shared: None,
    };
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 560.0])
            .with_position([0.0, 0.0]),
        ..Default::default()
    };
    eframe::run_native("lucid-webview spike", opts, Box::new(|_| Ok(Box::new(app))))
}
