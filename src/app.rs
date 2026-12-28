//! The editor window.

use crate::doc::*;
use crate::filedlg::{FileDialog, Purpose};
use crate::geom::*;
use crate::keys::{self, Action, Combo, Keymap};
use crate::stitch::{self, Cache, Cmd};
use crate::prims::{self, ArcKind, Param, Prim};
use crate::measure::{self, Units};
use crate::formats::{self, DstOpts, Format, Loaded};
use crate::{autosave, batch, charts, clip, ops, render, scan, shapelib, svgimp, text, threads, trace, vector};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    Select,
    Nodes,
    Rect,
    Ellipse,
    Pen,
    Text,
    Pan,
    /// draw orientation lines across an object (manual direction)
    Guide,
    /// cut objects in two along a dragged line
    Knife,
    /// arc, fan or chord
    Arc,
    /// free-hand pencil
    Pencil,
    /// measure distance and angle between two points
    Measure,
}

/// Arrow keys move the selection this much (mm); with Shift, the big step.
const ARROW_STEP: f64 = 0.5;
const ARROW_STEP_BIG: f64 = 5.0;
/// Shift while dragging snaps rotations / copy angles to this (degrees).
const ANGLE_SNAP: f64 = 15.0;
/// How far (mm) the pencil's smoothed outline may stray from the hand trail.
const PENCIL_SMOOTH_MM: f64 = 0.3;

/// Closed rings and open lines of an object, for previews (stitch objects
/// show their outer box).
fn item_outlines(it: &Item) -> Vec<Vec<P>> {
    match &it.body {
        Body::Shape(s) => s
            .flat()
            .into_iter()
            .map(|(mut v, closed)| {
                if closed {
                    if let Some(f) = v.first().copied() {
                        v.push(f);
                    }
                }
                v
            })
            .collect(),
        Body::Stitches(_) => {
            let b = it.bbox();
            if !b.is_valid() {
                return Vec::new();
            }
            vec![vec![b.min, p(b.max.x, b.min.y), b.max, p(b.min.x, b.max.y), b.min]]
        }
    }
}

/// Is `q` inside the closed polygon `poly`?
fn in_lasso(q: P, poly: &[P]) -> bool {
    point_in_polys(q, &[poly.to_vec()])
}

/// The selection without locked (or vanished) objects.
fn unlocked(items: &[Item], sel: &[usize]) -> Vec<usize> {
    sel.iter().copied().filter(|&i| items.get(i).is_some_and(|it| !it.locked)).collect()
}

/// Visible, unlocked objects a free-hand loop catches: its centre or any
/// point of its outline inside.
fn lasso_hits(items: &[Item], loop_pts: &[P]) -> Vec<usize> {
    (0..items.len())
        .filter(|&i| items[i].visible && !items[i].locked)
        .filter(|&i| {
            let b = items[i].bbox();
            b.is_valid() && (in_lasso(b.center(), loop_pts) || item_outlines(&items[i]).iter().flatten().any(|q| in_lasso(*q, loop_pts)))
        })
        .collect()
}

/// Gap (0..=centers.len()) where a row dropped at screen y lands:
/// the number of rows whose vertical centre is above y.
fn drop_slot(centers: &[f32], y: f32) -> usize {
    centers.iter().filter(|&&c| c < y).count()
}

/// Maximum number of buttons in the quick access bar.
const MAX_QUICK_BAR: usize = 14;
/// Icon of the menu at the end of each side panel's first row.
const PANEL_MENU: &str = "☰";
/// Maximum number of recent files saved in settings.
const MAX_RECENT: usize = 10;
/// Maximum number of recent files shown in the start window.
const MAX_WELCOME_RECENT: usize = 8;
/// Width of an auto-hidden panel strip (points).
const STRIP_W: f32 = 24.0;
/// Delay before an auto-hidden panel closes after the pointer leaves (seconds).
const AUTO_HIDE_DELAY: f64 = 0.4;

/// Where a side panel sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Dock {
    Left,
    Right,
    Floating,
}

/// Saved layout of one side panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct PanelState {
    dock: Dock,
    auto_hide: bool,
    shown: bool,
}

/// Saved layout of both side panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Panels {
    order: PanelState,
    side: PanelState,
}

impl Default for Panels {
    fn default() -> Self {
        Panels {
            order: PanelState { dock: Dock::Left, auto_hide: false, shown: true },
            side: PanelState { dock: Dock::Right, auto_hide: false, shown: true },
        }
    }
}

fn panel_from_json(v: &serde_json::Value, def: PanelState) -> PanelState {
    let Some(o) = v.as_object() else { return def };
    let Some(dock) = o.get("dock").and_then(|x| serde_json::from_value::<Dock>(x.clone()).ok()) else { return def };
    let Some(auto_hide) = o.get("auto_hide").and_then(|x| x.as_bool()) else { return def };
    let Some(shown) = o.get("shown").and_then(|x| x.as_bool()) else { return def };
    PanelState { dock, auto_hide: auto_hide && dock != Dock::Floating, shown }
}

impl Panels {
    fn to_json(self) -> serde_json::Value {
        serde_json::json!({ "order": self.order, "side": self.side })
    }

    fn from_json(v: &serde_json::Value) -> Self {
        let def = Panels::default();
        let Some(o) = v.as_object() else { return def };
        Panels {
            order: o.get("order").map(|x| panel_from_json(x, def.order)).unwrap_or(def.order),
            side: o.get("side").map(|x| panel_from_json(x, def.side)).unwrap_or(def.side),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WhichPanel {
    Order,
    Side,
}

impl WhichPanel {
    fn title(self) -> &'static str {
        match self {
            WhichPanel::Order => "Ordem e formas",
            WhichPanel::Side => "Cor, costura e texto",
        }
    }

    fn panel_id(self) -> &'static str {
        match self {
            WhichPanel::Order => "order",
            WhichPanel::Side => "side",
        }
    }

    fn strip_id(self) -> &'static str {
        match self {
            WhichPanel::Order => "order_strip",
            WhichPanel::Side => "side_strip",
        }
    }

    fn overlay_id(self) -> &'static str {
        match self {
            WhichPanel::Order => "order_overlay",
            WhichPanel::Side => "side_overlay",
        }
    }

    fn float_id(self) -> &'static str {
        match self {
            WhichPanel::Order => "order_float",
            WhichPanel::Side => "side_float",
        }
    }

    fn default_width(self) -> f32 {
        match self {
            WhichPanel::Order => 184.0,
            WhichPanel::Side => 280.0,
        }
    }
}

/// Unsaved runtime state for one side panel (auto-hide overlay and floating drag).
struct PanelRuntime {
    width: f32,
    peek: bool,
    left_at: Option<f64>,
    strip_rect: Option<Rect>,
    overlay_rect: Option<Rect>,
    float_rect: Option<Rect>,
    float_dragging: bool,
    float_drop: Option<Dock>,
}

impl PanelRuntime {
    fn new(default_width: f32) -> Self {
        PanelRuntime {
            width: default_width,
            peek: false,
            left_at: None,
            strip_rect: None,
            overlay_rect: None,
            float_rect: None,
            float_dragging: false,
            float_drop: None,
        }
    }

    fn reset_transient(&mut self) {
        self.peek = false;
        self.left_at = None;
        self.strip_rect = None;
        self.overlay_rect = None;
        self.float_rect = None;
        self.float_dragging = false;
        self.float_drop = None;
    }
}

/// Insert `path` at the front of `list`, keeping absolute paths, no duplicates, capped at `MAX_RECENT`.
fn push_recent(list: &mut Vec<PathBuf>, path: PathBuf) {
    let abs = if path.is_absolute() {
        path
    } else {
        std::env::current_dir().map(|d| d.join(&path)).unwrap_or(path)
    };
    list.retain(|p| p != &abs);
    list.insert(0, abs);
    list.truncate(MAX_RECENT);
}

fn load_recent(s: &serde_json::Value) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Some(arr) = s.get("recentes").and_then(|v| v.as_array()) else { return out };
    for v in arr {
        if let Some(p) = v.as_str() {
            let pb = PathBuf::from(p);
            if pb.is_absolute() && !out.contains(&pb) {
                out.push(pb);
                if out.len() >= MAX_RECENT {
                    break;
                }
            }
        }
    }
    out
}

fn load_autosave_mins(s: &serde_json::Value) -> u32 {
    match s.get("copia_minutos").and_then(|v| v.as_u64()) {
        Some(0) => 0,
        Some(n) => (n as u32).clamp(autosave::EVERY_RANGE.0, autosave::EVERY_RANGE.1),
        None => autosave::EVERY_DEFAULT,
    }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Folder path of `p`, replacing `$HOME` with `~`.
fn short_folder(p: &Path) -> String {
    let Some(par) = p.parent() else { return String::new() };
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if let Ok(rel) = par.strip_prefix(&home) {
            return if rel.as_os_str().is_empty() { "~".into() } else { format!("~/{}", rel.display()) };
        }
    }
    par.display().to_string()
}

/// Combine key event modifiers with the frame's modifier state.
fn merge_mods(mut a: egui::Modifiers, b: egui::Modifiers) -> egui::Modifiers {
    a.alt |= b.alt;
    a.ctrl |= b.ctrl;
    a.shift |= b.shift;
    a.mac_cmd |= b.mac_cmd;
    a.command |= b.command;
    a
}

/// Actions that should not repeat while their shortcut key is held.
fn is_toggle_action(a: Action) -> bool {
    matches!(
        a,
        Action::ToggleStitches
            | Action::ToggleRealistic
            | Action::ToggleGrid
            | Action::ToggleJumps
            | Action::ToggleCuts
            | Action::Play
            | Action::Measure
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(c: P, h: f64) -> Item {
        Item::shape("q", Shape::new(vec![rect_path(c - p(h, h), c + p(h, h))], Sewing::default()))
    }

    #[test]
    fn lasso_and_locked_objects() {
        let mut items = vec![square(p(0.0, 0.0), 5.0), square(p(30.0, 0.0), 5.0), square(p(0.0, 30.0), 5.0)];
        // a triangle around the first two squares, missing the third
        let lasso = vec![p(-10.0, -10.0), p(45.0, -10.0), p(10.0, 12.0)];
        assert_eq!(lasso_hits(&items, &lasso), vec![0, 1]);
        items[1].locked = true;
        assert_eq!(lasso_hits(&items, &lasso), vec![0]);
        // locked objects drop out of the selection, so the arrows can't move them
        let sel = unlocked(&items, &[0, 1, 2]);
        assert_eq!(sel, vec![0, 2]);
        let before = items[1].bbox();
        for &i in &sel {
            items[i].transform(&Affine::translate(ARROW_STEP, 0.0));
        }
        assert_eq!(items[1].bbox().min.x, before.min.x);
        assert!((items[0].bbox().min.x - (-5.0 + ARROW_STEP)).abs() < 1e-9);
    }

    /// The whole window, driven by a simulated mouse.
    struct Mouse {
        app: App,
        ctx: egui::Context,
        frame: eframe::Frame,
        time: f64,
    }

    impl Mouse {
        fn new() -> Self {
            let ctx = egui::Context::default();
            let app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), Some(PathBuf::from("unused.png")));
            let mut m = Mouse { app, ctx, frame: eframe::Frame::_new_kittest(), time: 0.0 };
            m.app.shot = None;
            m.step(vec![]);
            m.step(vec![]);
            m
        }

        fn step(&mut self, events: Vec<egui::Event>) {
            self.time += 0.05;
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1360.0, 860.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let (app, frame) = (&mut self.app, &mut self.frame);
            self.ctx.run_ui(raw, |ui| eframe::App::ui(app, ui, frame)).textures_delta.clear();
        }

        fn button(&mut self, pos: Pos2, pressed: bool) {
            self.step(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
        }

        fn click(&mut self, at: Pos2) {
            self.step(vec![egui::Event::PointerMoved(at)]);
            self.button(at, true);
            self.button(at, false);
            self.step(vec![]);
        }

        /// Press at `a`, move to `b` in steps; released only if asked.
        fn drag(&mut self, a: Pos2, b: Pos2, release: bool) {
            self.step(vec![egui::Event::PointerMoved(a)]);
            self.button(a, true);
            for k in 1..=8 {
                self.step(vec![egui::Event::PointerMoved(a.lerp(b, k as f32 / 8.0))]);
            }
            if release {
                self.button(b, false);
                self.step(vec![]);
            }
        }

        fn names(&self) -> Vec<&str> {
            self.app.items.iter().map(|i| i.name.as_str()).collect()
        }
    }

    #[test]
    fn drag_rows_with_the_mouse() {
        let mut m = Mouse::new();
        assert_eq!(m.names(), ["Coração", "Anel", "Estrela"]);
        let rows = m.app.order_rects.clone();
        assert_eq!(rows.len(), 3);
        // grabbed by the thumbnail, which also takes clicks
        let thumb = |i: usize| Pos2::new(rows[i].min.x + 36.0, rows[i].center().y);
        m.click(thumb(1));
        assert_eq!(m.app.sel, [1]);
        // dropped at its own place, or away from the list: nothing changes
        let undo = m.app.undo.len();
        m.drag(thumb(0), thumb(0) + egui::vec2(0.0, 12.0), true);
        m.drag(thumb(0), Pos2::new(700.0, 500.0), true);
        // Esc cancels, even with the button still down
        m.drag(thumb(0), rows[2].center_bottom(), false);
        assert!(m.app.order_drag == Some(OrderDrag::Items));
        m.step(vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        m.button(rows[2].center_bottom(), false);
        assert_eq!(m.names(), ["Coração", "Anel", "Estrela"]);
        assert_eq!(m.app.undo.len(), undo);
        // the first row to the end, one undo step
        m.drag(thumb(0), rows[2].center_bottom(), true);
        assert_eq!(m.names(), ["Anel", "Estrela", "Coração"]);
        assert_eq!(m.app.sel, [2]);
        assert_eq!(m.app.undo.len(), undo + 1);
        // two selected rows move together
        m.app.sel = vec![1, 2];
        m.drag(thumb(2), rows[0].center_top(), true);
        assert_eq!(m.names(), ["Estrela", "Coração", "Anel"]);
        assert_eq!(m.app.sel, [0, 1]);
        // a locked row stays
        m.app.items[0].locked = true;
        m.drag(thumb(0), rows[2].center_bottom(), true);
        assert_eq!(m.names(), ["Estrela", "Coração", "Anel"]);
    }

    #[test]
    fn drag_colors_with_the_mouse() {
        let mut m = Mouse::new();
        let mut heart = m.app.items[0].clone();
        heart.name = "Coração 2".into();
        m.app.items.push(heart);
        m.app.order_by_color = true;
        m.app.changed();
        m.step(vec![]);
        m.step(vec![]);
        // red (two objects), blue, gold: gold to the top
        let rows = m.app.order_rects.clone();
        assert_eq!(rows.len(), 3);
        m.drag(rows[2].center(), rows[0].center_top(), true);
        assert_eq!(m.names(), ["Estrela", "Coração", "Coração 2", "Anel"]);
        m.click(rows[1].center());
        assert_eq!(m.app.sel, [1, 2]);
    }

    #[test]
    fn drop_slot_positions() {
        let cs = [20.0, 60.0, 100.0];
        assert_eq!(drop_slot(&[], 10.0), 0);
        assert_eq!(drop_slot(&cs, 0.0), 0);
        assert_eq!(drop_slot(&cs, 20.0), 0);
        assert_eq!(drop_slot(&cs, 20.1), 1);
        assert_eq!(drop_slot(&cs, 59.9), 1);
        assert_eq!(drop_slot(&cs, 80.0), 2);
        assert_eq!(drop_slot(&cs, 100.0), 2);
        assert_eq!(drop_slot(&cs, 140.0), 3);
    }

    #[test]
    fn custom_shortcut_runs_and_old_does_not() {
        let mut m = Mouse::new();
        m.app.sel = vec![0];
        let old = m.app.keymap.get(Action::Duplicate).expect("Duplicate should have a default shortcut");
        let custom = Combo { command: true, shift: true, alt: false, key: egui::Key::D };
        assert!((old.command, old.shift, old.alt, old.key) != (custom.command, custom.shift, custom.alt, custom.key));
        assert!(m.app.keymap.set(Action::Duplicate, Some(custom)).is_ok());
        let before = m.app.items.len();
        let press = |m: &mut Mouse, c: &Combo| {
            let mut modifiers = egui::Modifiers::NONE;
            modifiers.alt = c.alt;
            modifiers.ctrl = c.command;
            modifiers.shift = c.shift;
            modifiers.command = c.command;
            m.step(vec![egui::Event::Key {
                key: c.key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }]);
        };
        press(&mut m, &old);
        assert_eq!(m.app.items.len(), before);
        press(&mut m, &Combo { command: true, shift: true, alt: false, key: egui::Key::D });
        assert_eq!(m.app.items.len(), before + 1);
    }

    #[test]
    fn changing_trims_changes_cuts() {
        let mut m = Mouse::new();
        let sew = Sewing { fill: FillKind::Tatami, fill_color: 5, line: LineKind::None, ..Sewing::default() };
        let a = Item::shape("A", Shape::new(vec![rect_path(p(-30.0, -5.0), p(-20.0, 5.0))], sew.clone()));
        let b = Item::shape("B", Shape::new(vec![rect_path(p(20.0, -5.0), p(30.0, 5.0))], sew));
        m.app.items = vec![a, b];
        m.app.trims = Trims { quando: TrimWhen::Always, minimo_mm: 2.0 };
        m.app.changed();
        m.app.rebuild();
        let cuts_always = m.app.cuts.len();
        m.app.trims = Trims { quando: TrimWhen::Never, minimo_mm: 2.0 };
        m.app.changed();
        m.app.rebuild();
        let cuts_never = m.app.cuts.len();
        assert!(cuts_always > 0);
        assert_eq!(cuts_never, 0);
    }

    #[test]
    fn run_action_undo_after_change() {
        let mut m = Mouse::new();
        let before: Vec<String> = m.names().into_iter().map(String::from).collect();
        m.app.sel = vec![0];
        m.app.run_action(Action::Duplicate);
        assert_eq!(m.app.items.len(), before.len() + 1);
        m.app.run_action(Action::Undo);
        let after: Vec<String> = m.names().into_iter().map(String::from).collect();
        assert_eq!(after, before);
    }

    #[test]
    fn remove_quick_bar_button() {
        let mut m = Mouse::new();
        let n = m.app.quick_bar.len();
        assert!(n > 0);
        assert_eq!(m.app.quick_bar_rects.len(), n);
        let first = m.app.quick_bar[0];
        m.app.remove_quick_bar(0);
        m.step(vec![]);
        assert_eq!(m.app.quick_bar.len(), n - 1);
        assert!(!m.app.quick_bar.contains(&first));
        assert_eq!(m.app.quick_bar_rects.len(), n - 1);
    }

    #[test]
    fn beginner_pane_does_not_change_sewing_when_drawn() {
        let mut m = Mouse::new();
        m.app.sel = vec![0];
        m.app.side = Side::Sewing;
        if let Body::Shape(sh) = &mut m.app.items[0].body {
            sh.sew.line = LineKind::Running;
            sh.sew.run_pitch = 3.7;
            sh.sew.satin_width = 4.2;
            sh.sew.fill_angle = 73.0;
            sh.sew.fill_stitch_len = 5.1;
            sh.sew.underlay = false;
            sh.sew.pull_comp = 0.45;
            sh.sew.dir_mode = DirMode::Fixed;
            sh.sew.skip_under = true;
        }
        let before = shape_sew(&m.app.items, 0).unwrap();
        let undo_before = m.app.undo.len();
        m.app.simple_sewing = true;
        m.step(vec![]);
        m.step(vec![]);
        let after = shape_sew(&m.app.items, 0).unwrap();
        assert!(same_sew(&before, &after));
        assert_eq!(m.app.undo.len(), undo_before);
    }

    #[test]
    fn recent_list_no_duplicates_and_capped() {
        let mut list = Vec::new();
        for i in 0..12 {
            push_recent(&mut list, PathBuf::from(format!("/tmp/desenho_{i}.bordado")));
        }
        assert_eq!(list.len(), MAX_RECENT);
        assert_eq!(list[0], PathBuf::from("/tmp/desenho_11.bordado"));
        assert_eq!(list[MAX_RECENT - 1], PathBuf::from("/tmp/desenho_2.bordado"));
        // re-adding an existing path moves it to the front without duplicating
        push_recent(&mut list, PathBuf::from("/tmp/desenho_5.bordado"));
        assert_eq!(list.len(), MAX_RECENT);
        assert_eq!(list[0], PathBuf::from("/tmp/desenho_5.bordado"));
        assert_eq!(list.iter().filter(|p| **p == PathBuf::from("/tmp/desenho_5.bordado")).count(), 1);
    }

    #[test]
    fn recover_copy_restores_doc_and_discards_old() {
        let dir = std::env::temp_dir().join(format!("openstitch-app-recover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let old_pid = if std::process::id() == 424242 { 424243 } else { 424242 };
        let copy = autosave::Copy {
            nome: "Flor".into(),
            caminho: Some(PathBuf::from("/tmp/flor.bordado")),
            salvo_em: 1_700_000_000,
            projeto: Project {
                format: "bordado-1".into(),
                hoop: Hoop { w: 200.0, h: 300.0 },
                items: vec![square(p(10.0, 20.0), 8.0)],
                guias: RulerGuides { x: vec![-15.0, 15.0], y: vec![25.0] },
                cortes: Trims { quando: TrimWhen::BetweenObjects, minimo_mm: 7.5 },
                linhas: Default::default(),
                tecido: Default::default(),
            },
        };
        let old_path = autosave::write(&dir, old_pid, &copy).unwrap();
        let found = autosave::left_behind(&dir, std::process::id(), |_| false);
        assert_eq!(found.len(), 1);

        let mut m = Mouse::new();
        m.app.recover_from(&dir, found[0].clone()).unwrap();
        assert_eq!(m.app.items.len(), 1);
        assert_eq!(m.app.items[0].name, "q");
        assert_eq!(m.app.hoop, Hoop { w: 200.0, h: 300.0 });
        assert_eq!(m.app.guides, RulerGuides { x: vec![-15.0, 15.0], y: vec![25.0] });
        assert_eq!(m.app.trims, Trims { quando: TrimWhen::BetweenObjects, minimo_mm: 7.5 });
        assert_eq!(m.app.doc_name, "Flor");
        assert_eq!(m.app.project_path, Some(PathBuf::from("/tmp/flor.bordado")));
        assert_ne!(m.app.edits, m.app.edits_saved);
        assert_eq!(m.app.edits, m.app.edits_copied);
        assert!(!old_path.exists());
        assert!(dir.join(format!("{}.json", std::process::id())).exists());

        m.app.remove_recovery_in(&dir);
        assert!(!dir.join(format!("{}.json", std::process::id())).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recovering_keeps_unsaved_work_undoable() {
        let dir = std::env::temp_dir().join(format!("openstitch-app-recover-undo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut m = Mouse::new();
        m.app.sel = vec![0];
        m.app.run_action(Action::Duplicate);
        let n = m.app.items.len();
        let mut copy = m.app.recovery_copy();
        copy.projeto.items = vec![square(p(0.0, 0.0), 8.0)];
        let path = autosave::write(&dir, 424242, &copy).unwrap();
        m.app.recover_from(&dir, autosave::Found { path, copy }).unwrap();
        assert_eq!(m.app.items.len(), 1);
        m.app.run_action(Action::Undo);
        assert_eq!(m.app.items.len(), n);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_from_start_window_replaces_sample() {
        let dir = std::env::temp_dir().join(format!("openstitch-app-start-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        // a file that cannot be opened keeps the sample
        let mut m = Mouse::new();
        m.app.edits = 0;
        let names: Vec<String> = m.names().into_iter().map(String::from).collect();
        m.app.open_from_start(dir.join("falta.pes"));
        assert_eq!(m.names(), names);
        // a picture starts from an empty page with the chosen hoop
        let png = dir.join("figura.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 20, 20, 255])).save(&png).unwrap();
        m.app.welcome_hoop = Hoop { w: 100.0, h: 100.0 };
        m.app.open_from_start(png.clone());
        assert!(m.app.items.is_empty() && m.app.trace_dlg.is_some());
        assert_eq!(m.app.hoop, Hoop { w: 100.0, h: 100.0 });
        // with work in the window the file is added to it
        let mut m = Mouse::new();
        m.app.sel = vec![0];
        m.app.run_action(Action::Duplicate);
        let n = m.app.items.len();
        m.app.open_from_start(png);
        assert_eq!(m.app.items.len(), n);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_action_icon_has_a_glyph() {
        let m = Mouse::new();
        let missing: Vec<&str> = Action::ALL
            .iter()
            .map(|a| a.icon())
            .chain([PANEL_MENU, "🕒", "🏠", "🗔", "🖼", "◀", "▶", "✕"])
            .filter(|t| !m.ctx.fonts_mut(|f| f.has_glyphs(&FontId::proportional(12.5), t)))
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn panel_states_json_roundtrip_and_bad_values() {
        let custom = Panels {
            order: PanelState { dock: Dock::Right, auto_hide: true, shown: true },
            side: PanelState { dock: Dock::Floating, auto_hide: false, shown: false },
        };
        let v = custom.to_json();
        assert_eq!(Panels::from_json(&v), custom);

        assert_eq!(Panels::from_json(&serde_json::json!(null)), Panels::default());
        assert_eq!(Panels::from_json(&serde_json::json!("bad")), Panels::default());
        assert_eq!(
            Panels::from_json(&serde_json::json!({
                "order": {"dock": "top", "auto_hide": true, "shown": true},
                "side": 123
            })),
            Panels::default()
        );
        let fixed = Panels::from_json(&serde_json::json!({
            "order": {"dock": "floating", "auto_hide": true, "shown": true}
        }));
        assert_eq!(fixed.order.dock, Dock::Floating);
        assert!(!fixed.order.auto_hide);
        assert_eq!(fixed.side, Panels::default().side);
    }

    #[test]
    fn drag_rows_when_order_docked_right_and_floating() {
        let mut m = Mouse::new();
        assert_eq!(m.names(), ["Coração", "Anel", "Estrela"]);

        // docked on the right
        m.app.panels.order.dock = Dock::Right;
        m.step(vec![]);
        m.step(vec![]);
        let rows = m.app.order_rects.clone();
        assert_eq!(rows.len(), 3);
        assert!(rows[0].min.x > 600.0);
        let thumb = |r: &[Rect], i: usize| Pos2::new(r[i].min.x + 36.0, r[i].center().y);
        m.drag(thumb(&rows, 0), rows[2].center_bottom(), true);
        assert_eq!(m.names(), ["Anel", "Estrela", "Coração"]);

        // floating window
        m.app.panels.order.dock = Dock::Floating;
        m.step(vec![]);
        m.step(vec![]);
        let rows = m.app.order_rects.clone();
        assert_eq!(rows.len(), 3);
        m.drag(thumb(&rows, 0), rows[2].center_bottom(), true);
        assert_eq!(m.names(), ["Estrela", "Coração", "Anel"]);
    }

    #[test]
    fn closed_panel_leaves_canvas_wider() {
        let mut m = Mouse::new();
        let w_both = m.app.canvas_rect.unwrap().width();
        m.app.panels.order.shown = false;
        m.step(vec![]);
        m.step(vec![]);
        let w_one = m.app.canvas_rect.unwrap().width();
        assert!(w_one > w_both + 100.0);
        m.app.panels.side.shown = false;
        m.step(vec![]);
        m.step(vec![]);
        let w_none = m.app.canvas_rect.unwrap().width();
        assert!(w_none > w_one + 100.0);
    }

    #[test]
    fn edits_counter_changes_on_edit_not_on_frames() {
        let mut m = Mouse::new();
        let e0 = m.app.edits;
        for _ in 0..5 {
            m.step(vec![]);
        }
        assert_eq!(m.app.edits, e0);
        m.app.sel = vec![0];
        m.app.run_action(Action::Duplicate);
        assert!(m.app.edits > e0);
        let e1 = m.app.edits;
        for _ in 0..3 {
            m.step(vec![]);
        }
        assert_eq!(m.app.edits, e1);
    }

    #[test]
    fn dst_dialog_confirm_undo_and_cut_jumps() {
        let dir = std::env::temp_dir().join(format!("openstitch-app-dst-confirm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);

        let mut m = Mouse::new();
        m.app.rebuild();
        let expected_blocks = m.app.runs.len();
        assert!(expected_blocks >= 2);
        let dst_bytes = formats::write(Format::Dst, &m.app.runs, "amostra", &m.app.dst).unwrap();
        let dst_path = dir.join("amostra.dst");
        std::fs::write(&dst_path, &dst_bytes).unwrap();

        let before_len = m.app.items.len();
        m.app.open_path(dst_path);
        m.step(vec![]);
        m.step(vec![]);

        assert!(m.app.colors_dlg.is_some());
        assert_eq!(m.app.items.len(), before_len);
        assert_eq!(m.app.colors_dlg.as_ref().unwrap().colors.len(), expected_blocks);

        // choose colours, then change cut_jumps and make sure the chosen colours stay
        let picked: Vec<u8> = (0..expected_blocks).map(|k| ((k * 7 + 10) % 64 + 1) as u8).collect();
        {
            let dlg = m.app.colors_dlg.as_mut().unwrap();
            dlg.colors = picked.clone();
            dlg.set_cut_jumps(5);
            assert_eq!(dlg.cut_jumps, 5);
            assert_eq!(dlg.colors, picked);
        }
        m.step(vec![]);

        let open_btn = m.app.colors_open_rect.expect("Abrir button rect");
        m.click(open_btn.center());

        assert!(m.app.colors_dlg.is_none());
        assert_eq!(m.app.items.len(), before_len + expected_blocks);
        let added = &m.app.items[before_len..];
        let got_colors: Vec<u8> = added.iter().map(|it| it.colors()[0]).collect();
        assert_eq!(got_colors, picked);
        let gid = added[0].group;
        assert!(gid.is_some());
        assert!(added.iter().all(|it| it.group == gid));

        // one Ctrl+Z takes all added blocks away
        let mut modifiers = egui::Modifiers::NONE;
        modifiers.ctrl = true;
        modifiers.command = true;
        m.step(vec![egui::Event::Key {
            key: egui::Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }]);
        assert_eq!(m.app.items.len(), before_len);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dst_dialog_cancel_adds_nothing() {
        let dir = std::env::temp_dir().join(format!("openstitch-app-dst-cancel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);

        let mut m = Mouse::new();
        m.app.rebuild();
        let dst_bytes = formats::write(Format::Dst, &m.app.runs, "amostra", &m.app.dst).unwrap();
        let dst_path = dir.join("amostra.dst");
        std::fs::write(&dst_path, &dst_bytes).unwrap();

        let before_len = m.app.items.len();
        m.app.open_path(dst_path.clone());
        m.step(vec![]);
        m.step(vec![]);
        assert!(m.app.colors_dlg.is_some());
        let cancel_btn = m.app.colors_cancel_rect.expect("Cancelar button rect");
        m.click(cancel_btn.center());
        assert!(m.app.colors_dlg.is_none());
        assert_eq!(m.app.items.len(), before_len);

        // Esc also cancels
        m.app.open_path(dst_path.clone());
        m.step(vec![]);
        assert!(m.app.colors_dlg.is_some());
        m.step(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        assert!(m.app.colors_dlg.is_none());
        assert_eq!(m.app.items.len(), before_len);

        // open_from_start keeps the blank page while waiting and after cancelling
        let mut m2 = Mouse::new();
        m2.app.edits = 0;
        m2.app.open_from_start(dst_path);
        assert!(m2.app.items.is_empty());
        assert!(m2.app.colors_dlg.is_some());
        m2.step(vec![]);
        m2.step(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        assert!(m2.app.colors_dlg.is_none());
        assert!(m2.app.items.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_dst_exp_jef_and_open_jef() {
        let dir = std::env::temp_dir().join(format!("openstitch-app-formats-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);

        let mut m = Mouse::new();
        m.app.rebuild();
        let blocks = m.app.runs.len();
        assert!(blocks >= 2);

        for (purpose, fmt, file) in [
            (Purpose::Export(Format::Dst), Format::Dst, "teste.dst"),
            (Purpose::Export(Format::Exp), Format::Exp, "teste.exp"),
            (Purpose::Export(Format::Jef), Format::Jef, "teste.jef"),
        ] {
            let path = dir.join(file);
            m.app.save_to(purpose, path.clone());
            let bytes = std::fs::read(&path).unwrap();
            let loaded = formats::read(fmt, &bytes, m.app.dst.saltos_corte).unwrap();
            assert_eq!(loaded.runs.len(), blocks);
            if !fmt.has_colors() {
                assert!(m.app.status.contains("o arquivo não guarda as cores: anote a ordem delas"));
            }
        }

        // a JEF opens directly without asking for colours
        let before = m.app.items.len();
        m.app.open_path(dir.join("teste.jef"));
        assert!(m.app.colors_dlg.is_none());
        assert_eq!(m.app.items.len(), before + blocks);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_dst_defaults_and_clamps() {
        assert_eq!(load_dst(&serde_json::json!({})), DstOpts::default());
        assert_eq!(load_dst(&serde_json::json!({"dst": "bad"})), DstOpts::default());
        assert_eq!(
            load_dst(&serde_json::json!({"dst": {"marcar_cortes": false, "saltos_corte": 99}})),
            DstOpts { marcar_cortes: false, saltos_corte: formats::CUT_JUMPS_RANGE.1 }
        );
    }

    #[test]
    fn export_submenu_lists_writable_formats_except_pes() {
        let mut m = Mouse::new();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1360.0, 860.0))),
            time: Some(1.0),
            ..Default::default()
        };
        let app = &mut m.app;
        m.ctx
            .run_ui(raw, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    app.export_other_menu(ui);
                });
            })
            .textures_delta
            .clear();
        let expected: Vec<Format> = Format::ALL.iter().copied().filter(|&f| f != Format::Pes && f.can_write()).collect();
        assert_eq!(m.app.export_menu_formats, expected);
        assert!(!m.app.export_menu_formats.contains(&Format::Pes));
        assert!(!m.app.export_menu_formats.contains(&Format::Phc));
    }

    #[test]
    fn open_new_format_with_colors_adds_blocks_directly() {
        let dir = std::env::temp_dir().join(format!("openstitch-app-hus-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut m = Mouse::new();
        m.app.rebuild();
        let blocks = m.app.runs.len();
        assert!(blocks >= 2);
        let hus_path = dir.join("amostra.hus");
        let bytes = formats::write(Format::Hus, &m.app.runs, "amostra", &m.app.dst).unwrap();
        std::fs::write(&hus_path, bytes).unwrap();

        let before = m.app.items.len();
        m.app.open_path(hus_path);
        m.step(vec![]);
        assert!(m.app.colors_dlg.is_none());
        assert_eq!(m.app.items.len(), before + blocks);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn batch_window_converts_folder_and_shows_summary() {
        let dir = std::env::temp_dir().join(format!("openstitch-app-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut m = Mouse::new();
        m.app.rebuild();
        let pes_bytes = formats::write(Format::Pes, &m.app.runs, "amostra", &m.app.dst).unwrap();
        std::fs::write(dir.join("um.pes"), &pes_bytes).unwrap();
        std::fs::write(dir.join("dois.pes"), &pes_bytes).unwrap();

        m.app.batch.open = true;
        m.app.batch.folder = dir.display().to_string();
        m.app.batch.format = Format::Dst;
        m.app.batch.cached_folder = None;
        m.step(vec![]);
        m.step(vec![]);

        assert_eq!(m.app.batch.cached_count, 2);
        let btn = m.app.batch_convert_rect.expect("Converter button rect");
        m.click(btn.center());

        let rep = m.app.batch.report.as_ref().expect("batch report");
        assert_eq!(rep.done(), 2);
        assert_eq!(rep.failed(), 0);
        assert_eq!(m.app.status, rep.summary());
        assert!(dir.join("convertidos-dst").join("um.dst").exists());
        assert!(dir.join("convertidos-dst").join("dois.dst").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scanner_action_without_tool_sets_status() {
        let mut m = Mouse::new();
        m.app.scan_override = Some(None);
        m.app.start_scan();
        assert_eq!(
            m.app.status,
            "Nenhum programa de scanner encontrado. Instale o scanimage (SANE) ou um programa de digitalização."
        );
        assert!(m.app.scan_rx.is_none());
    }

    #[test]
    fn paste_image_opens_trace_dialog() {
        let mut m = Mouse::new();
        m.app.clip_override = Some(Some(image::RgbaImage::from_pixel(16, 16, image::Rgba([200, 30, 30, 255]))));
        let mut modifiers = egui::Modifiers::NONE;
        modifiers.ctrl = true;
        modifiers.command = true;
        m.step(vec![egui::Event::Key {
            key: egui::Key::V,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }]);
        let dlg = m.app.trace_dlg.as_ref().expect("trace dialog for pasted image");
        assert_eq!(dlg.name, "Imagem colada");
        assert_eq!(m.app.status, "Imagem colada da área de transferência");

        // clipboard text holding OpenStitch objects pastes objects instead of image
        m.app.trace_dlg = None;
        let before = m.app.items.len();
        let js = serde_json::to_string(&vec![m.app.items[0].clone()]).unwrap();
        m.app.clip_override = Some(Some(image::RgbaImage::from_pixel(16, 16, image::Rgba([20, 200, 30, 255]))));
        m.step(vec![egui::Event::Paste(format!("{CLIP_TAG}{js}"))]);
        assert!(m.app.trace_dlg.is_none());
        assert_eq!(m.app.items.len(), before + 1);
    }

    struct ResetThreads;
    impl Drop for ResetThreads {
        fn drop(&mut self) {
            threads::set_custom(Default::default());
            let _ = charts::set_current(charts::DEFAULT_ID);
        }
    }

    #[test]
    fn color_picker_click_uses_opencolours_custom_slot() {
        let _lock = threads::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _reset = ResetThreads;
        threads::set_custom(Default::default());
        let oc = charts::set_current(charts::DEFAULT_ID).unwrap();
        assert!(oc.linhas.len() > 3);

        let mut m = Mouse::new();
        m.app.sel = vec![0];
        m.app.side = Side::Color;
        m.app.target = Target::Region;
        m.step(vec![]);
        m.step(vec![]);

        let idx = 3;
        assert!(m.app.palette_rects.len() > idx);
        let target_rect = m.app.palette_rects[idx];
        m.click(target_rect.center());

        let sew = shape_sew(&m.app.items, 0).unwrap();
        assert!(sew.fill_color >= threads::FIRST_CUSTOM);
        assert!(threads::is_custom(sew.fill_color));
        assert_eq!(threads::linha(sew.fill_color).codigo, oc.linhas[idx].codigo);
    }

    #[test]
    fn save_project_keeps_only_used_custom_slots() {
        let _lock = threads::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _reset = ResetThreads;
        threads::set_custom(Default::default());

        let dir = std::env::temp_dir().join(format!("openstitch-app-save-slots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let oc = charts::opencolours();
        let used_slot = charts::slot_for_entry(&oc, 0).unwrap();
        let unused_slot = charts::slot_for_entry(&oc, 1).unwrap();
        assert!(used_slot >= threads::FIRST_CUSTOM);
        assert!(unused_slot >= threads::FIRST_CUSTOM);

        let mut m = Mouse::new();
        if let Body::Shape(sh) = &mut m.app.items[0].body {
            sh.sew.fill_color = used_slot;
        }
        m.app.tecido = Tecido::Malha;
        let path = dir.join("com_cartela.bordado");
        m.app.save_to(Purpose::SaveProject, path.clone());

        let data = std::fs::read(&path).unwrap();
        let proj: Project = serde_json::from_slice(&data).unwrap();
        assert_eq!(proj.linhas.len(), 1);
        assert!(proj.linhas.contains_key(&used_slot));
        assert!(!proj.linhas.contains_key(&unused_slot));
        assert_eq!(proj.tecido, Tecido::Malha);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_old_project_without_linhas_or_tecido_gives_medio() {
        let _lock = threads::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _reset = ResetThreads;
        threads::set_custom(Default::default());

        let dir = std::env::temp_dir().join(format!("openstitch-app-old-proj-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let old_json = serde_json::json!({
            "format": "bordado-1",
            "hoop": { "w": 130.0, "h": 180.0 },
            "items": [square(p(0.0, 0.0), 10.0)],
            "guias": { "x": [], "y": [] },
            "cortes": { "quando": "entre_objetos", "minimo_mm": 5.0 }
        });
        let path = dir.join("antigo.bordado");
        std::fs::write(&path, serde_json::to_vec_pretty(&old_json).unwrap()).unwrap();

        let mut m = Mouse::new();
        m.app.tecido = Tecido::Toalha;
        m.app.cache.set_tecido(Tecido::Toalha);
        m.app.open_path(path);

        assert_eq!(m.app.tecido, Tecido::Medio);
        assert_eq!(m.app.cache.tecido(), Tecido::Medio);
        assert!(threads::custom().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hoops_for_filters_by_machine() {
        let all = hoops_for("qualquer");
        assert_eq!(all.len(), HOOPS.len());
        let limited = MAQUINAS
            .iter()
            .find(|m| !hoop_fits(m, 272.0, 408.0))
            .expect("should have a machine smaller than the largest hoop");
        let filtered = hoops_for(limited.id);
        assert!(!filtered.is_empty());
        assert!(filtered.len() < HOOPS.len());
        assert!(filtered.iter().all(|&(_, w, h)| hoop_fits(limited, w, h)));
        assert!(!filtered.iter().any(|&(_, w, h)| w == 272.0 && h == 408.0));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Home,
    Arrange,
    Image,
    View,
    Shape,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Color,
    Sewing,
    Text,
}

/// What the left panel shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LeftTab {
    Order,
    Shapes,
}

/// Active drag-to-reorder in the sewing order panel.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OrderDrag {
    Items,
    Color(u8),
}

/// Pixels of a library thumbnail picture (drawn at 52 px).
const LIB_THUMB_PX: usize = 96;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Line,
    Region,
}

enum Drag {
    None,
    Move { start: P, orig: Vec<(usize, Item)>, bbox: BBox },
    Scale { handle: usize, bbox: BBox, orig: Vec<(usize, Item)> },
    Rotate { center: P, a0: f64, orig: Vec<(usize, Item)> },
    Box { start: P, cur: P },
    Node { item: usize, sub: usize, node: usize, part: u8 },
    NewShape { start: P, cur: P },
    /// drawing with the pencil (the trail so far)
    Pencil { pts: Vec<P> },
    PenHandle,
    Template { start: P, orig: P },
    Guide { start: P, cur: P },
    /// the knife's cutting line while it is dragged
    Knife { start: P, cur: P },
    /// moving one end of an orientation line (item, line, end 0/1, where it is now)
    GuideEnd { item: usize, k: usize, end: usize, line: [P; 2] },
    /// free-hand selection: objects, or points with the point tool
    Lasso { pts: Vec<P>, nodes: bool },
    /// a rectangle around points with the point tool
    NodeBox { start: P, cur: P },
    /// moving several picked points at once
    Nodes { start: P, orig: Vec<((usize, usize, usize), Node)> },
    /// a guide line pulled from a ruler, or an existing one moved (`idx`);
    /// dropped back on its ruler (`remove`), it goes away
    RulerGuide { vertical: bool, idx: Option<usize>, pos: f64, remove: bool },
    /// the measuring tool's line
    Measure { start: P, cur: P },
}

/// Thickness of the rulers along the canvas edges (points).
const RULER_PX: f32 = 18.0;
/// How close (points) the pointer must be to grab a guide line.
const GUIDE_GRAB_PX: f32 = 4.0;
/// How close (points) a measured end must be to an outline point to stick to it.
const MEASURE_SNAP_PX: f64 = 8.0;
/// Side of the reference window's picture (points).
const OVERVIEW_PX: f32 = 220.0;

/// Length of the calibration bar: 10 cm, or 3 inches.
fn calib_bar_mm(u: Units) -> f64 {
    match u {
        Units::Mm => 100.0,
        Units::Inch => 3.0 * measure::MM_PER_INCH,
    }
}

/// A length field shown and typed in the chosen unit; the value stays in mm.
fn len_drag(v: &mut f64, u: Units) -> egui::DragValue<'_> {
    let d = egui::DragValue::new(v);
    match u {
        Units::Mm => d.suffix(" mm"),
        Units::Inch => d.custom_formatter(move |x, _| u.num(x)).custom_parser(move |t| u.parse(t)).suffix(" pol"),
    }
}

/// Which arranged copy (or parallel lines) the Organizar dialog makes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ArrKind {
    Mirror,
    Line,
    Grid,
    Circle,
    Floral,
    Offset,
}

impl ArrKind {
    fn title(self) -> &'static str {
        match self {
            ArrKind::Mirror => "Cópia espelhada",
            ArrKind::Line => "Cópias em linha",
            ArrKind::Grid => "Cópias em grade",
            ArrKind::Circle => "Cópias em círculo",
            ArrKind::Floral => "Padrão floral",
            ArrKind::Offset => "Linhas paralelas",
        }
    }
}

/// Settings of the Organizar dialog (kept between uses).
#[derive(Clone)]
struct ArrangeDlg {
    open: bool,
    kind: ArrKind,
    count: usize,
    gap: f64,
    angle: f64,
    rows: usize,
    cols: usize,
    gap_y: f64,
    rx: f64,
    ry: f64,
    turn: bool,
    side: crate::arrange::Side,
    petals: usize,
    distance: f64,
    weld: bool,
    offset: f64,
    lines: usize,
    outward: bool,
}

impl Default for ArrangeDlg {
    fn default() -> Self {
        ArrangeDlg {
            open: false,
            kind: ArrKind::Line,
            count: 3,
            gap: 2.0,
            angle: 0.0,
            rows: 2,
            cols: 3,
            gap_y: 2.0,
            rx: 30.0,
            ry: 30.0,
            turn: true,
            side: crate::arrange::Side::Right,
            petals: 6,
            distance: 0.0,
            weld: true,
            offset: 2.0,
            lines: 1,
            outward: true,
        }
    }
}

struct Template {
    tex: egui::TextureHandle,
    aspect: f64,
    center: P,
    width_mm: f64,
    opacity: f32,
    visible: bool,
    above: bool,
}

struct TraceDlg {
    img: image::RgbaImage,
    tex: egui::TextureHandle,
    opts: trace::TraceOpts,
    name: String,
}

struct ColorsDlg {
    data: Vec<u8>,
    format: Format,
    name: String,
    path: PathBuf,
    loaded: Loaded,
    colors: Vec<u8>,
    picking: Option<usize>,
    cut_jumps: u32,
}

impl ColorsDlg {
    /// Re-read the file bytes with a new DST cut-jump threshold, keeping chosen colours.
    fn set_cut_jumps(&mut self, cut_jumps: u32) {
        let cut_jumps = cut_jumps.clamp(formats::CUT_JUMPS_RANGE.0, formats::CUT_JUMPS_RANGE.1);
        self.cut_jumps = cut_jumps;
        if let Ok(l) = formats::read(self.format, &self.data, cut_jumps) {
            let mut colors = Vec::with_capacity(l.runs.len());
            for (k, r) in l.runs.iter().enumerate() {
                colors.push(self.colors.get(k).copied().unwrap_or(r.color));
            }
            self.loaded = l;
            self.colors = colors;
            if self.picking.is_some_and(|i| i >= self.colors.len()) {
                self.picking = None;
            }
        }
    }
}

struct BatchDlg {
    open: bool,
    folder: String,
    format: Format,
    cached_folder: Option<String>,
    cached_count: usize,
    report: Option<batch::BatchReport>,
    error: Option<String>,
}

impl Default for BatchDlg {
    fn default() -> Self {
        let folder = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"))
            .display()
            .to_string();
        BatchDlg {
            open: false,
            folder,
            format: Format::Dst,
            cached_folder: None,
            cached_count: 0,
            report: None,
            error: None,
        }
    }
}

#[derive(Default)]
struct ChartsDlg {
    open: bool,
    selected_id: String,
    edit: Option<charts::Chart>,
    edit_orig_id: String,
    dirty: bool,
    delete_confirm: Option<String>,
    msg: String,
    msg_err: bool,
}

#[derive(Default)]
struct SwapChartDlg {
    open: bool,
    target_id: String,
    result: String,
    result_err: bool,
}

fn hoops_for(maquina_id: &str) -> Vec<(&'static str, f64, f64)> {
    let m = maquina(maquina_id);
    HOOPS.iter().copied().filter(|&(_, w, h)| hoop_fits(m, w, h)).collect()
}

fn unique_chart_name(base: &str, existing: &[charts::Chart]) -> String {
    let taken = |cand: &str| {
        let sl = charts::slug(cand);
        existing.iter().any(|c| c.nome.eq_ignore_ascii_case(cand) || c.id == sl)
    };
    if !taken(base) {
        return base.to_string();
    }
    let mut n = 2usize;
    loop {
        let cand = format!("{base} ({n})");
        if !taken(&cand) {
            return cand;
        }
        n += 1;
    }
}

fn next_free_code(linhas: &[threads::Linha]) -> String {
    let mut n = linhas.len() + 1;
    loop {
        let code = format!("{n:03}");
        if !linhas.iter().any(|l| l.codigo.eq_ignore_ascii_case(&code)) {
            return code;
        }
        n += 1;
    }
}

fn chart_entry_label(chart_id: &str, entry: &threads::Linha) -> String {
    if chart_id == "classica" {
        entry
            .codigo
            .parse::<u8>()
            .map(threads::label)
            .unwrap_or_else(|_| format!("{} {}", entry.codigo, entry.nome))
    } else {
        format!("{} {}", entry.codigo, entry.nome)
    }
}

fn draw_chart_picker(
    ui: &mut egui::Ui,
    id_salt: &str,
    cur: u8,
    mut rects_out: Option<&mut Vec<Rect>>,
) -> Option<Result<u8, String>> {
    let tip = "Cartela de linhas em uso. Trocar aqui não muda as cores já usadas; para isso use Trocar cores para outra cartela.";
    let all = charts::all();
    let mut chart = charts::current();
    let mut switched: Option<String> = None;
    ui.horizontal(|ui| {
        ui.label("Cartela:").on_hover_text(tip);
        egui::ComboBox::from_id_salt((id_salt, "chart"))
            .selected_text(chart.nome.as_str())
            .width((ui.available_width() - 8.0).clamp(120.0, 220.0))
            .show_ui(ui, |ui| {
                for ch in &all {
                    if ui.selectable_label(ch.id == chart.id, ch.nome.as_str()).clicked() && ch.id != chart.id {
                        switched = Some(ch.id.clone());
                    }
                }
            })
            .response
            .on_hover_text(tip);
    });
    if let Some(id) = switched {
        if let Ok(ch) = charts::set_current(&id) {
            save_setting("cartela", ch.id.as_str());
            chart = ch;
        }
    }
    ui.add_space(4.0);
    let cur_rgb = threads::rgb(cur);
    let is_classic = chart.id == "classica";
    if let Some(v) = rects_out.as_deref_mut() {
        v.clear();
    }
    let mut picked: Option<Result<u8, String>> = None;
    egui::ScrollArea::vertical()
        .id_salt((id_salt, "swatches"))
        .max_height(220.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            if chart.linhas.is_empty() {
                ui.label(RichText::new("Esta cartela não tem cores.").small().weak());
                return;
            }
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            ui.horizontal_wrapped(|ui| {
                for (i, entry) in chart.linhas.iter().enumerate() {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), Sense::click());
                    if let Some(v) = rects_out.as_deref_mut() {
                        v.push(rect);
                    }
                    let col = Color32::from_rgb(entry.rgb[0], entry.rgb[1], entry.rgb[2]);
                    ui.painter().rect_filled(rect, 2.0, col);
                    let selected = if is_classic {
                        entry.codigo.parse::<u8>().ok() == Some(cur)
                    } else {
                        entry.rgb == cur_rgb
                    };
                    let st = if selected {
                        Stroke::new(2.5, SEL_BLUE)
                    } else {
                        Stroke::new(1.0, Color32::from_gray(150))
                    };
                    ui.painter().rect_stroke(rect, 2.0, st, StrokeKind::Inside);
                    let hover = chart_entry_label(&chart.id, entry);
                    if resp.on_hover_text(hover).clicked() {
                        picked = Some(charts::slot_for_entry(&chart, i));
                    }
                }
            });
        });
    picked
}

struct Shot {
    path: PathBuf,
    frame: u32,
    requested: bool,
    result: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
    /// frames spent waiting for the agent's first call (with --permitir-agente)
    waited: u32,
}

pub struct App {
    ctx: egui::Context,
    items: Vec<Item>,
    hoop: Hoop,
    sel: Vec<usize>,
    tool: Tool,
    tab: Tab,
    side: Side,
    target: Target,
    defaults: Sewing,
    zoom: f32,
    pan: Vec2,
    fit_pending: bool,
    cache: Cache,
    runs: Vec<Run>,
    stream: Vec<Cmd>,
    /// thread cut positions in the current stream (command index, needle point)
    cuts: Vec<(usize, P)>,
    dirty: bool,
    undo: Vec<Vec<Item>>,
    redo: Vec<Vec<Item>>,
    clipboard: Vec<Item>,
    drag: Drag,
    pen: Vec<Node>,
    node_sel: Option<(usize, usize, usize)>,
    show_stitches: bool,
    show_outlines: bool,
    realistic: bool,
    /// realistic thread look (thickness, shine, light angle; saved)
    look: render::Look,
    look_dirty: bool,
    show_jumps: bool,
    show_cuts: bool,
    show_grid: bool,
    snap: bool,
    grid_mm: f64,
    sim_pos: f64,
    sim_playing: bool,
    sim_speed: f32,
    files: FileDialog,
    trace_dlg: Option<TraceDlg>,
    colors_dlg: Option<ColorsDlg>,
    batch: BatchDlg,
    charts_dlg: ChartsDlg,
    swap_dlg: SwapChartDlg,
    export_chart: Option<charts::Chart>,
    tecido: Tecido,
    maquina: String,
    scan_rx: Option<std::sync::mpsc::Receiver<Result<PathBuf, String>>>,
    template: Option<Template>,
    fonts: Vec<PathBuf>,
    font_idx: usize,
    text: String,
    text_size: f64,
    text_spacing: f64,
    status: String,
    doc_name: String,
    project_path: Option<PathBuf>,
    design_dlg: bool,
    run_pick: usize,
    shot: Option<Shot>,
    cursor_mm: Option<P>,
    attr_edit: bool,
    fit_frames: u32,
    /// dark editor theme
    dark: bool,
    /// pastes since the last copy (each lands a little further away)
    paste_count: u32,
    /// a copy was just dropped with the right button held: don't open the
    /// right-click menu when that button comes up
    ctx_suppress: bool,
    /// where the right-click menu was opened (paste lands there)
    menu_at: Option<P>,
    /// a move would drop a copy (right button or Ctrl held)
    copy_hint: bool,
    /// the orientation line picked with the Orientação tool (object, line)
    guide_sel: Option<(usize, usize)>,
    /// the line under the mouse in the Sewing pane's list
    guide_hover: Option<(usize, usize)>,
    /// the live link to an AI agent (on while the person allows it)
    agent: Option<crate::agent_link::Link>,
    /// the agent's last tool call, shown in the status bar
    agent_last: String,
    /// Arquivo → Configurações window
    settings_open: bool,
    /// hoop for new designs (saved)
    default_hoop: Hoop,
    /// the AI prompt panel
    ai: AiPanel,
    /// select with a free-hand lasso instead of a rectangle
    lasso: bool,
    /// points picked together with the point tool (object, line, point)
    nodes_sel: Vec<(usize, usize, usize)>,
    /// typed size change, %
    scale_pct: f64,
    /// keep the proportions when typing a width or height
    keep_ratio: bool,
    /// typed rotation, degrees
    rot_deg: f64,
    /// arranged copies / parallel lines dialog
    arr: ArrangeDlg,
    /// screenshots: open the circle-copy window on the first frame
    shot_circle: bool,
    shot_select: bool,
    /// the left panel: sewing order or the shape library
    left_tab: LeftTab,
    /// list colours instead of individual objects in the sewing order panel
    order_by_color: bool,
    /// active drag-to-reorder in the sewing order panel
    order_drag: Option<OrderDrag>,
    /// where the rows of that list were drawn, for the mouse tests
    #[cfg(test)]
    order_rects: Vec<Rect>,
    /// the shape library, read when its panel first opens
    lib: Option<shapelib::Library>,
    lib_query: String,
    lib_cat: Option<String>,
    /// longer side of shapes put from the library (mm)
    lib_size: f64,
    lib_thumbs: std::collections::HashMap<usize, egui::TextureHandle>,
    /// a library shape being dragged towards the canvas
    lib_drag: Option<usize>,
    /// where the canvas was last frame (to put clicked shapes in its middle)
    canvas_rect: Option<Rect>,
    /// corner radius for new rectangles (mm, 0 = square corners)
    corner_r: f64,
    /// the arc tool: kind and angles (degrees, 0 = right, clockwise)
    arc_kind: ArcKind,
    arc_start: f64,
    arc_end: f64,
    /// the pencil closes the outline into a filled shape
    pencil_close: bool,
    /// guide lines pulled from the rulers (saved with the project)
    guides: RulerGuides,
    show_guides: bool,
    /// dragged objects and drawn points touch the guide lines
    snap_guides: bool,
    /// the grid as lines (every fifth stronger) instead of dots
    grid_lines: bool,
    /// lengths shown in mm or inches (saved)
    units: Units,
    /// screen calibration: real size of 100% zoom (saved; 1 = 96 points per inch)
    screen_scale: f64,
    /// the calibration window and the length the person measured on the screen
    calib_open: bool,
    calib_measured: f64,
    /// the last measure, shown while the Medir tool is on
    measure: Option<(P, P)>,
    /// the reference window: the whole design small, with the visible area
    overview: bool,
    /// thread cut rule for this document
    trims: Trims,
    /// default thread cut rule for new designs (saved)
    default_trims: Trims,
    /// DST thread cut options (saved)
    dst: DstOpts,
    /// keyboard shortcuts (saved)
    keymap: Keymap,
    /// action waiting for a new shortcut key press in Configurações
    key_wait: Option<Action>,
    /// status or error line in the shortcuts settings section
    key_msg: String,
    key_msg_err: bool,
    /// actions pinned to the quick access bar (saved)
    quick_bar: Vec<Action>,
    /// where the quick bar buttons were drawn, for tests
    #[cfg(test)]
    quick_bar_rects: Vec<Rect>,
    /// simplified sewing panel for beginners (saved)
    simple_sewing: bool,
    /// one-shot flags to expand sections when opening Configurações
    open_keys_sec: bool,
    open_bar_sec: bool,
    /// document edit counter, compared against last save and last recovery copy
    edits: u64,
    edits_copied: u64,
    edits_saved: u64,
    /// minutes between recovery copies (0 = off; saved)
    autosave_mins: u32,
    /// last non-zero interval remembered when toggling the checkbox
    autosave_last_mins: u32,
    autosave_at: Instant,
    autosave_rx: Option<std::sync::mpsc::Receiver<Result<u64, String>>>,
    autosave_err_shown: bool,
    /// left-behind recovery copies found on start
    recoveries: Vec<autosave::Found>,
    /// recovery file awaiting a second click to discard
    discard_confirm: Option<PathBuf>,
    /// small recovery window (used when start window is off or a file was given on CLI)
    recovery_open: bool,
    /// start window ("Bem-vindo")
    welcome_open: bool,
    /// whether to show the start window on launch (saved)
    show_welcome: bool,
    /// hoop picked in the start window for a blank design
    welcome_hoop: Hoop,
    /// the file dialog was opened by the start window
    from_start: bool,
    /// recently opened/saved files (saved)
    recent: Vec<PathBuf>,
    /// saved layout of both side panels (saved)
    panels: Panels,
    order_rt: PanelRuntime,
    side_rt: PanelRuntime,
    #[cfg(test)]
    colors_open_rect: Option<Rect>,
    #[cfg(test)]
    colors_cancel_rect: Option<Rect>,
    #[cfg(test)]
    batch_convert_rect: Option<Rect>,
    #[cfg(test)]
    export_menu_formats: Vec<Format>,
    #[cfg(test)]
    scan_override: Option<Option<scan::ScanTool>>,
    #[cfg(test)]
    clip_override: Option<Option<image::RgbaImage>>,
    #[cfg(test)]
    palette_rects: Vec<Rect>,
}

/// The AI prompt panel: which agent, its command templates and the request.
struct AiPanel {
    open: bool,
    kind: crate::assistant::AgentKind,
    templates: [String; 4],
    /// command lines for a follow-up in the same conversation ({sessao})
    continues: [String; 4],
    prompt: String,
    context: bool,
    lines: Arc<Mutex<Vec<String>>>,
    job: Option<crate::assistant::Job>,
    /// programs found on the PATH, per agent (checked when the panel opens)
    found: [bool; 4],
    /// the conversation the agent reported, so the next request continues it
    session: Arc<Mutex<Option<String>>>,
    /// which agent that conversation belongs to
    session_kind: Option<crate::assistant::AgentKind>,
}

impl AiPanel {
    fn load(s: &serde_json::Value) -> AiPanel {
        use crate::assistant::{AgentKind, KINDS};
        let kind = AgentKind::from_key(s.get("agente_ia").and_then(|v| v.as_str()).unwrap_or("claude"));
        let templates = KINDS.map(|k| s.pointer(&format!("/comandos_ia/{}", k.key())).and_then(|v| v.as_str()).map(String::from).unwrap_or_else(|| k.default_template().to_string()));
        let continues = KINDS.map(|k| s.pointer(&format!("/comandos_ia_continuar/{}", k.key())).and_then(|v| v.as_str()).map(String::from).unwrap_or_else(|| k.default_continue().to_string()));
        AiPanel {
            open: false,
            kind,
            templates,
            continues,
            prompt: String::new(),
            context: s.get("contexto_ia").and_then(|v| v.as_bool()).unwrap_or(true),
            lines: Default::default(),
            job: None,
            found: [false; 4],
            session: Default::default(),
            session_kind: None,
        }
    }

    /// The conversation a new request would continue, if any.
    fn current_session(&self) -> Option<String> {
        if self.session_kind != Some(self.kind) || self.continues[Self::idx(self.kind)].trim().is_empty() {
            return None;
        }
        self.session.lock().unwrap().clone()
    }

    fn new_conversation(&mut self) {
        *self.session.lock().unwrap() = None;
        self.session_kind = None;
    }

    fn idx(k: crate::assistant::AgentKind) -> usize {
        crate::assistant::KINDS.iter().position(|x| *x == k).unwrap_or(0)
    }

    fn template(&self) -> &str {
        &self.templates[Self::idx(self.kind)]
    }

    fn check_programs(&mut self) {
        for (i, k) in crate::assistant::KINDS.into_iter().enumerate() {
            let first = crate::assistant::split_words(&self.templates[i]).into_iter().next().unwrap_or_default();
            self.found[i] = k.runs_here() && crate::assistant::find_program(&first).is_some();
        }
    }

    fn save(&self) {
        let mut cmds = serde_json::Map::new();
        let mut conts = serde_json::Map::new();
        for (i, k) in crate::assistant::KINDS.into_iter().enumerate() {
            if self.templates[i] != k.default_template() {
                cmds.insert(k.key().into(), serde_json::json!(self.templates[i]));
            }
            if self.continues[i] != k.default_continue() {
                conts.insert(k.key().into(), serde_json::json!(self.continues[i]));
            }
        }
        save_setting("agente_ia", self.kind.key());
        save_setting("comandos_ia", serde_json::Value::Object(cmds));
        save_setting("comandos_ia_continuar", serde_json::Value::Object(conts));
        save_setting("contexto_ia", self.context);
    }

    fn say(&self, line: impl Into<String>) {
        let mut v = self.lines.lock().unwrap();
        v.push(line.into());
        let n = v.len();
        if n > crate::assistant::MAX_LINES {
            v.drain(..n - crate::assistant::MAX_LINES);
        }
    }
}

/// Marks the computer clipboard text that holds copied objects.
const CLIP_TAG: &str = "OpenStitch-objetos:";
const SEL_BLUE: Color32 = Color32::from_rgb(30, 90, 220);

/// Colours of the editor around the design (light or dark theme).
#[derive(Clone, Copy)]
struct Theme {
    page_bg: Color32,
    ribbon: Color32,
    status: Color32,
    sim: Color32,
    fabric: Color32,
    shadow: Color32,
    grid: Color32,
    grid_line: Color32,
    grid_major: Color32,
    axis: Color32,
    border: Color32,
    ruler_bg: Color32,
    ruler_ink: Color32,
    ruler_corner: Color32,
    frame: Color32,
    handle: Color32,
    ink: Color32,
    row_sel: Color32,
}

const LIGHT: Theme = Theme {
    page_bg: Color32::from_rgb(192, 192, 192),
    ribbon: Color32::from_rgb(236, 240, 246),
    status: Color32::from_rgb(225, 229, 236),
    sim: Color32::from_rgb(244, 246, 250),
    fabric: Color32::WHITE,
    shadow: Color32::from_gray(150),
    grid: Color32::from_gray(170),
    grid_line: Color32::from_gray(232),
    grid_major: Color32::from_gray(205),
    axis: Color32::from_gray(150),
    border: Color32::from_gray(110),
    ruler_bg: Color32::from_rgb(248, 248, 248),
    ruler_ink: Color32::from_gray(80),
    ruler_corner: Color32::from_rgb(232, 232, 232),
    frame: Color32::from_gray(60),
    handle: Color32::BLACK,
    ink: Color32::BLACK,
    row_sel: Color32::from_rgb(205, 222, 250),
};

const DARK: Theme = Theme {
    page_bg: Color32::from_rgb(24, 25, 28),
    ribbon: Color32::from_rgb(38, 40, 44),
    status: Color32::from_rgb(32, 34, 38),
    sim: Color32::from_rgb(42, 44, 48),
    fabric: Color32::from_rgb(56, 58, 62),
    shadow: Color32::from_rgb(10, 10, 12),
    grid: Color32::from_gray(92),
    grid_line: Color32::from_gray(66),
    grid_major: Color32::from_gray(82),
    axis: Color32::from_gray(125),
    border: Color32::from_gray(110),
    ruler_bg: Color32::from_rgb(34, 36, 40),
    ruler_ink: Color32::from_gray(170),
    ruler_corner: Color32::from_rgb(44, 46, 50),
    frame: Color32::from_gray(200),
    handle: Color32::from_gray(235),
    ink: Color32::from_gray(235),
    row_sel: Color32::from_rgb(40, 70, 130),
};

fn settings_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("openstitch").join("settings.json"))
}

fn load_settings() -> serde_json::Value {
    if cfg!(test) {
        return serde_json::json!({});
    }
    settings_file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|d| serde_json::from_slice::<serde_json::Value>(&d).ok())
        .filter(|v| v.is_object())
        .unwrap_or_else(|| serde_json::json!({}))
}

/// Change one saved setting, keeping the others.
fn save_setting(key: &str, value: impl Into<serde_json::Value>) {
    if cfg!(test) {
        return;
    }
    if let Some(f) = settings_file() {
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut v = load_settings();
        v[key] = value.into();
        let _ = std::fs::write(f, serde_json::to_string_pretty(&v).unwrap_or_default());
    }
}

/// The saved thread cut choice for new designs.
fn load_trims(s: &serde_json::Value) -> Trims {
    s.get("cortes_de_linha")
        .and_then(|v| serde_json::from_value::<Trims>(v.clone()).ok())
        .unwrap_or_default()
        .clamped()
}

/// The saved DST thread cut option.
fn load_dst(s: &serde_json::Value) -> DstOpts {
    s.get("dst")
        .and_then(|v| serde_json::from_value::<DstOpts>(v.clone()).ok())
        .unwrap_or_default()
        .clamped()
}

/// The saved hoop for new designs (130 × 180 mm unless changed).
fn load_hoop(s: &serde_json::Value) -> Hoop {
    let a = s.get("bastidor_padrao").and_then(|v| v.as_array());
    let w = a.and_then(|a| a.first()).and_then(|v| v.as_f64()).filter(|v| (20.0..=1000.0).contains(v));
    let h = a.and_then(|a| a.get(1)).and_then(|v| v.as_f64()).filter(|v| (20.0..=1000.0).contains(v));
    match (w, h) {
        (Some(w), Some(h)) => Hoop { w, h },
        _ => Hoop { w: 130.0, h: 180.0 },
    }
}

/// The saved theme choice (dark unless the person picked light).
fn load_dark() -> bool {
    load_settings().get("dark").and_then(|d| d.as_bool()).unwrap_or(true)
}

fn save_dark(dark: bool) {
    save_setting("dark", dark);
}

/// The saved realistic thread look (defaults when missing).
fn load_look(s: &serde_json::Value) -> render::Look {
    let def = render::Look::default();
    let obj = s.get("visual_realista");
    let f = |k: &str, d: f64| obj.and_then(|v| v.get(k)).and_then(|v| v.as_f64()).unwrap_or(d);
    render::Look {
        thread_mm: f("espessura_mm", def.thread_mm),
        shine: f("brilho", def.shine),
        light_deg: f("luz_graus", def.light_deg),
    }
    .clamped()
}

fn save_look(look: render::Look) {
    save_setting(
        "visual_realista",
        serde_json::json!({
            "espessura_mm": look.thread_mm,
            "brilho": look.shine,
            "luz_graus": look.light_deg,
        }),
    );
}

fn c32(idx: u8) -> Color32 {
    let c = threads::rgb(idx);
    Color32::from_rgb(c[0], c[1], c[2])
}

fn shape_sew(items: &[Item], i: usize) -> Option<Sewing> {
    if let Some(Body::Shape(s)) = items.get(i).map(|x| &x.body) {
        Some(s.sew.clone())
    } else {
        None
    }
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, screenshot: Option<PathBuf>) -> Self {
        let dark = load_dark();
        cc.egui_ctx.set_visuals(if dark { egui::Visuals::dark() } else { egui::Visuals::light() });
        install_symbol_fonts(&cc.egui_ctx);
        let fonts = text::find_fonts();
        let font_idx = fonts
            .iter()
            .position(|p| p.file_name().map_or(false, |n| n.to_string_lossy().to_lowercase().contains("sans-bold")))
            .or_else(|| fonts.iter().position(|p| p.to_string_lossy().to_lowercase().contains("sans")))
            .unwrap_or(0);
        let settings = load_settings();
        if let Some(id) = settings.get("cartela").and_then(|v| v.as_str()) {
            let _ = charts::set_current(id);
        }
        let maquina_id = settings
            .get("maquina")
            .and_then(|v| v.as_str())
            .map(|id| maquina(id).id.to_string())
            .unwrap_or_else(|| "qualquer".to_string());
        let agent_on = screenshot.is_none() && settings.get("agente").and_then(|v| v.as_bool()).unwrap_or(false);
        let default_hoop = load_hoop(&settings);
        let default_trims = load_trims(&settings);
        let dst = load_dst(&settings);
        let keymap = settings.get("atalhos").map(Keymap::from_json).unwrap_or_default();
        let mut quick_bar = settings.get("barra_rapida").map(keys::bar_from_json).unwrap_or_else(keys::default_bar);
        quick_bar.truncate(MAX_QUICK_BAR);
        let simple_sewing = settings.get("modo_costura").and_then(|v| v.as_str()) == Some("iniciante");
        let autosave_mins = load_autosave_mins(&settings);
        let autosave_last_mins = if autosave_mins > 0 { autosave_mins } else { autosave::EVERY_DEFAULT };
        let is_shot = screenshot.is_some();
        let recoveries = if !cfg!(test) && !is_shot {
            autosave::dir()
                .map(|d| autosave::left_behind(&d, std::process::id(), autosave::alive))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let show_welcome = settings.get("inicio").and_then(|v| v.as_bool()).unwrap_or(true);
        let welcome_open = !cfg!(test) && !is_shot && show_welcome;
        let recovery_open = !welcome_open && !recoveries.is_empty();
        let recent = if is_shot { Vec::new() } else { load_recent(&settings) };
        let panels = settings.get("paineis").map(Panels::from_json).unwrap_or_default();
        let mut app = App {
            ctx: cc.egui_ctx.clone(),
            items: sample_design(),
            hoop: default_hoop,
            sel: vec![0],
            tool: Tool::Select,
            tab: Tab::Home,
            side: Side::Sewing,
            target: Target::Region,
            defaults: Sewing::default(),
            zoom: 3.0,
            pan: Vec2::ZERO,
            fit_pending: true,
            cache: Cache::default(),
            runs: Vec::new(),
            stream: Vec::new(),
            cuts: Vec::new(),
            dirty: true,
            undo: Vec::new(),
            redo: Vec::new(),
            clipboard: Vec::new(),
            drag: Drag::None,
            pen: Vec::new(),
            node_sel: None,
            show_stitches: true,
            show_outlines: false,
            realistic: true,
            look: load_look(&settings),
            look_dirty: false,
            show_jumps: false,
            show_cuts: false,
            show_grid: true,
            snap: false,
            grid_mm: 10.0,
            sim_pos: f64::MAX,
            sim_playing: false,
            sim_speed: 400.0,
            files: FileDialog::new(),
            trace_dlg: None,
            colors_dlg: None,
            batch: BatchDlg::default(),
            charts_dlg: ChartsDlg::default(),
            swap_dlg: SwapChartDlg::default(),
            export_chart: None,
            tecido: Tecido::Medio,
            maquina: maquina_id,
            scan_rx: None,
            template: None,
            fonts,
            font_idx,
            text: "Bordado".into(),
            text_size: 12.0,
            text_spacing: 0.5,
            status: "Pronto".into(),
            doc_name: "Sem título".into(),
            project_path: None,
            design_dlg: false,
            run_pick: 0,
            shot: screenshot.map(|path| Shot { path, frame: 0, requested: false, result: Arc::new(Mutex::new(None)), waited: 0 }),
            cursor_mm: None,
            attr_edit: false,
            fit_frames: 0,
            dark,
            paste_count: 0,
            ctx_suppress: false,
            menu_at: None,
            copy_hint: false,
            guide_sel: None,
            guide_hover: None,
            agent: None,
            agent_last: String::new(),
            settings_open: false,
            default_hoop,
            ai: AiPanel::load(&settings),
            lasso: false,
            nodes_sel: Vec::new(),
            scale_pct: 100.0,
            keep_ratio: true,
            rot_deg: 0.0,
            arr: ArrangeDlg::default(),
            shot_circle: false,
            shot_select: false,
            left_tab: LeftTab::Order,
            order_by_color: false,
            order_drag: None,
            #[cfg(test)]
            order_rects: Vec::new(),
            lib: None,
            lib_query: String::new(),
            lib_cat: None,
            lib_size: shapelib::DEFAULT_SIZE_MM,
            lib_thumbs: Default::default(),
            lib_drag: None,
            canvas_rect: None,
            corner_r: 0.0,
            arc_kind: ArcKind::Fan,
            arc_start: 180.0,
            arc_end: 0.0,
            pencil_close: false,
            guides: RulerGuides::default(),
            show_guides: true,
            snap_guides: true,
            grid_lines: false,
            units: Units::from_key(settings.get("unidades").and_then(|v| v.as_str()).unwrap_or("mm")),
            screen_scale: settings.get("escala_tela").and_then(|v| v.as_f64()).filter(|v| (0.3..=3.0).contains(v)).unwrap_or(1.0),
            calib_open: false,
            calib_measured: 100.0,
            measure: None,
            overview: false,
            trims: default_trims,
            default_trims,
            dst,
            keymap,
            key_wait: None,
            key_msg: String::new(),
            key_msg_err: false,
            quick_bar,
            #[cfg(test)]
            quick_bar_rects: Vec::new(),
            simple_sewing,
            open_keys_sec: false,
            open_bar_sec: false,
            edits: 0,
            edits_copied: 0,
            edits_saved: 0,
            autosave_mins,
            autosave_last_mins,
            autosave_at: Instant::now(),
            autosave_rx: None,
            autosave_err_shown: false,
            recoveries,
            discard_confirm: None,
            recovery_open,
            welcome_open,
            show_welcome,
            welcome_hoop: default_hoop,
            from_start: false,
            recent,
            panels,
            order_rt: PanelRuntime::new(WhichPanel::Order.default_width()),
            side_rt: PanelRuntime::new(WhichPanel::Side.default_width()),
            #[cfg(test)]
            colors_open_rect: None,
            #[cfg(test)]
            colors_cancel_rect: None,
            #[cfg(test)]
            batch_convert_rect: None,
            #[cfg(test)]
            export_menu_formats: Vec::new(),
            #[cfg(test)]
            scan_override: None,
            #[cfg(test)]
            clip_override: None,
            #[cfg(test)]
            palette_rects: Vec::new(),
        };
        app.calib_measured = calib_bar_mm(app.units);
        if agent_on {
            app.start_agent();
        }
        // for screenshots of the windows: OPENSTITCH_ABRIR=assistente,configuracoes
        if let Ok(v) = std::env::var("OPENSTITCH_ABRIR") {
            app.ai.open = v.contains("assistente");
            app.settings_open = v.contains("configuracoes");
            if v.contains("organizar") {
                app.tab = Tab::Arrange;
            }
            if v.contains("forma") && !v.contains("formas") {
                app.tab = Tab::Shape;
            }
            // the shape library panel
            if v.contains("formas") {
                app.left_tab = LeftTab::Shapes;
            }
            // the first object selected, to show its side panel
            app.shot_select = v.contains("selecionar");
            // the last object selected with the circle-copy window open (after
            // the files given on the command line are opened)
            app.shot_circle = v.contains("circulo");
            // etapa 11: guide lines, a measure, the reference window, inches
            if v.contains("guias") {
                app.guides = RulerGuides { x: vec![-30.0, 30.0], y: vec![-45.0] };
                app.grid_lines = true;
            }
            if v.contains("medir") {
                app.tool = Tool::Measure;
                app.measure = Some((p(-30.0, -45.0), p(30.0, 20.0)));
            }
            app.overview = v.contains("referencia");
            if v.contains("exibir") {
                app.tab = Tab::View;
            }
            app.calib_open = v.contains("calibrar");
            if v.contains("polegadas") {
                app.units = Units::Inch;
                app.calib_measured = calib_bar_mm(app.units);
            }
            if v.contains("cortes") {
                app.show_cuts = true;
                app.show_jumps = true;
            }
            if v.contains("porcor") {
                app.order_by_color = true;
            }
            if v.contains("visual") {
                app.tab = Tab::View;
                app.look = render::Look { thread_mm: 0.6, shine: 1.6, light_deg: 90.0 };
            }
            if v.contains("imagem") {
                app.tab = Tab::Image;
            }
            if v.contains("iniciante") {
                app.simple_sewing = true;
            }
            if v.contains("atalhos") {
                app.settings_open = true;
                app.open_keys_sec = true;
                app.open_bar_sec = true;
            }
            if v.contains("inicio") {
                app.welcome_open = true;
            }
            if v.contains("paineis") {
                app.panels.order = PanelState { dock: Dock::Floating, auto_hide: false, shown: true };
                app.panels.side = PanelState { dock: Dock::Right, auto_hide: true, shown: true };
            }
            if v.contains("dst") {
                app.rebuild();
                if let Ok(data) = formats::write(Format::Dst, &app.runs, &app.doc_name, &app.dst) {
                    if let Ok(loaded) = formats::read(Format::Dst, &data, app.dst.saltos_corte) {
                        let colors = loaded.runs.iter().map(|r| r.color).collect();
                        app.colors_dlg = Some(ColorsDlg {
                            data,
                            format: Format::Dst,
                            name: "exemplo".into(),
                            path: PathBuf::new(),
                            loaded,
                            colors,
                            picking: None,
                            cut_jumps: app.dst.saltos_corte,
                        });
                    }
                }
            }
            if v.contains("lote") {
                app.batch.open = true;
                if let Ok(cwd) = std::env::current_dir() {
                    app.batch.folder = cwd.display().to_string();
                }
                app.batch.cached_folder = None;
            }
            if v.contains("cartelas") {
                app.open_charts_window(Some(charts::DEFAULT_ID));
            }
            if v.contains("trocarcartela") {
                app.open_swap_window(Some(charts::DEFAULT_ID));
            }
            if v.contains("paletacor") {
                app.side = Side::Color;
            }
            app.ai.check_programs();
        }
        if let Ok(path) = std::env::var("OPENSTITCH_FUNDO") {
            if !path.is_empty() {
                app.load_template(std::path::Path::new(&path), true);
            }
        }
        app
    }

    // ------------------------------------------------------------ AI agent link

    /// Allow the agent for this run only (`--permitir-agente`), without saving.
    pub fn allow_agent_now(&mut self) {
        self.start_agent();
    }

    /// Allow (or stop) an AI agent driving this window. Saved for next time.
    fn set_agent(&mut self, on: bool) {
        save_setting("agente", on);
        if on {
            self.start_agent();
        } else {
            self.agent = None;
            self.status = "Agente de IA desligado".into();
        }
    }

    fn start_agent(&mut self) {
        // closing the old link first frees the channel for the new one
        self.agent = None;
        let ctx = self.ctx.clone();
        match crate::agent_link::Link::start(crate::agent_link::socket_path(), move || ctx.request_repaint()) {
            Ok(l) => {
                self.agent = Some(l);
                self.status = "Agente de IA permitido: o que ele fizer aparece aqui e pode ser desfeito com Ctrl+Z".into();
            }
            Err(e) => self.status = format!("Agente de IA: {e}"),
        }
    }

    /// Run the tool calls the agent sent since the last frame.
    fn agent_step(&mut self) {
        let Some(link) = &self.agent else { return };
        let reqs: Vec<crate::agent_link::Request> = link.requests.try_iter().collect();
        for req in reqs {
            let res = self.agent_run(&req.name, &req.args);
            let _ = req.reply.send(res);
        }
    }

    /// One agent tool call on this window's design: it enters undo like any
    /// edit, and new objects come out selected.
    fn agent_run(&mut self, name: &str, args: &serde_json::Value) -> serde_json::Value {
        self.agent_last = name.to_string();
        self.status = format!("Agente de IA: {name}");
        if name == "desfazer" {
            if self.undo.is_empty() {
                return crate::agent_link::error("nada para desfazer");
            }
            self.undo();
            return serde_json::json!({"content": [{"type": "text", "text": format!("Desfeito na janela. O desenho tem {} objeto(s).", self.items.len())}], "isError": false});
        }
        let sig = |items: &[Item]| items.iter().map(|i| (i.rev, i.group, i.visible, i.name.clone())).collect::<Vec<_>>();
        let before = sig(&self.items);
        let old_len = self.items.len();
        let old = self.items.clone();
        let old_guides = self.guides.clone();
        let old_trims = self.trims;
        let old_tecido = self.tecido;
        let old_maquina = self.maquina.clone();
        let old_chart = charts::current().id;
        let mut srv = crate::mcp::Server::with_doc(std::mem::take(&mut self.items), self.hoop, self.doc_name.clone());
        srv.guides = self.guides.clone();
        srv.trims = self.trims;
        srv.tecido = self.tecido;
        srv.maquina = self.maquina.clone();
        let res = srv.call_result(name, args);
        self.guides = std::mem::take(&mut srv.guides);
        self.trims = srv.trims.clamped();
        self.tecido = srv.tecido;
        self.cache.set_tecido(self.tecido);
        self.maquina = maquina(&srv.maquina).id.to_string();
        if self.maquina != old_maquina {
            save_setting("maquina", self.maquina.as_str());
        }
        let new_chart = charts::current().id;
        if new_chart != old_chart {
            save_setting("cartela", new_chart.as_str());
        }
        let (items, hoop, doc_name) = srv.into_doc();
        if sig(&items) != before || hoop != self.hoop || doc_name != self.doc_name {
            self.items = old;
            self.checkpoint();
            self.items = items;
            self.hoop = hoop;
            self.doc_name = doc_name;
            self.sel = if self.items.len() > old_len && name != "abrir" && name != "novo_desenho" { (old_len..self.items.len()).collect() } else { self.sel.iter().copied().filter(|&i| i < self.items.len()).collect() };
            self.node_sel = None;
            self.guide_sel = None;
            self.drag = Drag::None;
            if matches!(name, "novo_desenho" | "abrir") {
                self.fit_pending = true;
            }
            self.changed();
        } else {
            self.items = items;
            if self.trims != old_trims || self.guides != old_guides || self.tecido != old_tecido {
                self.changed();
            }
        }
        res
    }

    fn theme(&self) -> Theme {
        if self.dark {
            DARK
        } else {
            LIGHT
        }
    }

    fn set_dark(&mut self, dark: bool) {
        self.dark = dark;
        self.ctx.set_visuals(if dark { egui::Visuals::dark() } else { egui::Visuals::light() });
        save_dark(dark);
    }

    // ------------------------------------------------------------ document ops

    fn checkpoint(&mut self) {
        self.undo.push(self.items.clone());
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.edits += 1;
    }

    fn project(&self) -> Project {
        Project {
            format: "bordado-1".into(),
            hoop: self.hoop,
            items: self.items.clone(),
            guias: self.guides.clone(),
            cortes: self.trims,
            linhas: threads::custom_used(&charts::used_colors(&self.items)),
            tecido: self.tecido,
        }
    }

    fn recovery_copy(&self) -> autosave::Copy {
        autosave::Copy {
            nome: self.doc_name.clone(),
            caminho: self.project_path.clone(),
            salvo_em: unix_now(),
            projeto: self.project(),
        }
    }

    fn remove_recovery_in(&mut self, dir: &Path) {
        if let Some(rx) = self.autosave_rx.take() {
            let _ = rx.recv_timeout(Duration::from_millis(500));
        }
        autosave::remove(dir, std::process::id());
    }

    fn remove_recovery(&mut self) {
        if cfg!(test) || self.shot.is_some() {
            return;
        }
        if let Some(dir) = autosave::dir() {
            self.remove_recovery_in(&dir);
        }
    }

    /// Put a recovered copy in the window, mark it unsaved, write a fresh copy for
    /// this run, and only after that succeeds discard the old file.
    fn recover_from(&mut self, dir: &Path, found: autosave::Found) -> Result<(), String> {
        let copy = found.copy.clone();
        // unsaved work in the window stays one Ctrl+Z away
        if self.edits != self.edits_saved {
            self.checkpoint();
        } else {
            self.undo.clear();
            self.redo.clear();
        }
        threads::load_project(&copy.projeto.linhas);
        self.tecido = copy.projeto.tecido;
        self.cache.set_tecido(self.tecido);
        self.items = copy.projeto.items;
        for it in &mut self.items {
            it.touch();
        }
        self.hoop = copy.projeto.hoop;
        self.guides = copy.projeto.guias;
        self.trims = copy.projeto.cortes.clamped();
        self.doc_name = if copy.nome.is_empty() { "Sem título".into() } else { copy.nome };
        self.project_path = copy.caminho;
        self.sel.clear();
        self.node_sel = None;
        self.nodes_sel.clear();
        self.guide_sel = None;
        self.fit_pending = true;
        self.dirty = true;
        // mark as not saved so future edits/autosaves treat it as unsaved
        self.edits_saved = 0;
        self.edits = self.edits.saturating_add(1).max(1);
        self.welcome_open = false;
        self.recovery_open = false;

        let fresh = autosave::write(dir, std::process::id(), &self.recovery_copy());
        match fresh {
            Ok(fresh_path) => {
                self.edits_copied = self.edits;
                self.autosave_at = Instant::now();
                self.autosave_err_shown = false;
                if found.path != fresh_path {
                    autosave::discard(&found);
                }
                self.recoveries.retain(|f| f.path != found.path);
                self.discard_confirm = None;
                self.status = format!("Desenho recuperado: {}", self.doc_name);
                Ok(())
            }
            Err(e) => {
                self.status = format!("Desenho recuperado, mas sem cópia nova: {e}");
                Err(e)
            }
        }
    }

    /// Periodic background recovery copy; never runs in tests or screenshot mode.
    fn autosave_step(&mut self, ctx: &egui::Context) {
        let mut done = None;
        if let Some(rx) = &self.autosave_rx {
            match rx.try_recv() {
                Ok(res) => done = Some(res),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.autosave_rx = None;
                }
            }
        }
        if let Some(res) = done {
            self.autosave_rx = None;
            match res {
                Ok(edits) => {
                    self.edits_copied = edits;
                    self.autosave_err_shown = false;
                }
                Err(e) => {
                    if !self.autosave_err_shown {
                        self.status = format!("Cópia de recuperação: {e}");
                        self.autosave_err_shown = true;
                    }
                }
            }
        }
        if cfg!(test) || self.shot.is_some() || self.autosave_mins == 0 {
            return;
        }
        if self.edits == self.edits_copied || self.edits == self.edits_saved {
            self.autosave_at = Instant::now();
            return;
        }
        if self.autosave_rx.is_some() {
            return;
        }
        let every = Duration::from_secs(self.autosave_mins as u64 * 60);
        let elapsed = self.autosave_at.elapsed();
        if elapsed < every {
            ctx.request_repaint_after(every - elapsed);
            return;
        }
        let Some(dir) = autosave::dir() else { return };
        let copy = self.recovery_copy();
        let edits = self.edits;
        let pid = std::process::id();
        let wake = ctx.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.autosave_rx = Some(rx);
        self.autosave_at = Instant::now();
        std::thread::spawn(move || {
            let res = autosave::write(&dir, pid, &copy).map(|_| edits);
            let _ = tx.send(res);
            wake.request_repaint();
        });
    }

    fn save_recent(&self) {
        // a screenshot run starts with an empty list: never write it over the real one
        if self.shot.is_some() {
            return;
        }
        let arr: Vec<String> = self.recent.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        save_setting("recentes", serde_json::json!(arr));
    }

    fn add_recent(&mut self, path: &Path) {
        push_recent(&mut self.recent, path.to_path_buf());
        self.save_recent();
    }

    fn remove_recent(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.save_recent();
    }

    fn clear_recent(&mut self) {
        self.recent.clear();
        self.save_recent();
    }

    fn undo(&mut self) {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.items, prev));
            self.sel.retain(|i| *i < self.items.len());
            self.node_sel = None;
            self.changed();
        }
    }

    fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.items, next));
            self.sel.retain(|i| *i < self.items.len());
            self.node_sel = None;
            self.changed();
        }
    }

    fn delete_selected(&mut self) {
        if self.sel.is_empty() {
            return;
        }
        self.checkpoint();
        let mut s = self.sel.clone();
        s.sort_unstable();
        s.dedup();
        for i in s.into_iter().rev() {
            if i < self.items.len() {
                self.items.remove(i);
            }
        }
        self.sel.clear();
        self.node_sel = None;
        self.changed();
    }

    fn sorted_sel(&self) -> Vec<usize> {
        let mut s: Vec<usize> = self.sel.iter().copied().filter(|i| *i < self.items.len()).collect();
        s.sort_unstable();
        s.dedup();
        s
    }

    /// Copy the selection to the editor's clipboard and to the computer's,
    /// so Ctrl+V always has something to paste (also in another window).
    fn copy(&mut self) {
        let items: Vec<Item> = self.sorted_sel().into_iter().map(|i| self.items[i].clone()).collect();
        if items.is_empty() {
            return;
        }
        self.status = format!("{} objeto(s) copiado(s)", items.len());
        if let Ok(js) = serde_json::to_string(&items) {
            self.ctx.copy_text(format!("{CLIP_TAG}{js}"));
        }
        self.clipboard = items;
        self.paste_count = 0;
    }

    fn clipboard_image(&mut self) -> Option<image::RgbaImage> {
        #[cfg(test)]
        if let Some(ov) = self.clip_override.take() {
            return ov;
        }
        clip::image()
    }

    fn paste_clipboard_image(&mut self) -> bool {
        if let Some(img) = self.clipboard_image() {
            self.open_image(img, "Imagem colada".into());
            self.status = "Imagem colada da área de transferência".into();
            true
        } else {
            false
        }
    }

    fn paste_action(&mut self, at: Option<P>) {
        if !self.paste_clipboard_image() {
            self.paste(at);
        }
    }

    /// Paste from the computer's clipboard text when it holds objects copied
    /// here; otherwise try a clipboard image, or fall back to the editor's own clipboard.
    fn paste_text(&mut self, text: &str) {
        if let Some(js) = text.strip_prefix(CLIP_TAG) {
            if let Ok(items) = serde_json::from_str::<Vec<Item>>(js) {
                if !items.is_empty() {
                    if !self.clipboard_matches(&items) {
                        self.clipboard = items;
                        self.paste_count = 0;
                    }
                    self.paste(None);
                    return;
                }
            }
        }
        if !self.paste_clipboard_image() {
            self.paste(None);
        }
    }

    fn clipboard_matches(&self, items: &[Item]) -> bool {
        items.len() == self.clipboard.len() && items.iter().zip(&self.clipboard).all(|(a, b)| a.name == b.name)
    }

    /// Give copies their own groups, so they don't join the originals'.
    fn regroup(&self, items: &mut [Item]) {
        let mut next = self.items.iter().filter_map(|i| i.group).max().unwrap_or(0) + 1;
        let mut map: Vec<(u32, u32)> = Vec::new();
        for it in items.iter_mut() {
            if let Some(g) = it.group {
                let n = match map.iter().find(|m| m.0 == g) {
                    Some(m) => m.1,
                    None => {
                        map.push((g, next));
                        next += 1;
                        next - 1
                    }
                };
                it.group = Some(n);
            }
        }
    }

    /// Paste the clipboard: at a point (the right-click spot), or a little
    /// further down-right each time.
    fn paste(&mut self, at: Option<P>) {
        if self.clipboard.is_empty() {
            self.status = "Nada para colar: copie um objeto ou uma imagem antes (Ctrl+C)".into();
            return;
        }
        self.paste_count += 1;
        let mut items = self.clipboard.clone();
        let t = match at {
            Some(q) => {
                let mut b = BBox::empty();
                for it in &items {
                    b.union(&it.bbox());
                }
                let c = if b.is_valid() { b.center() } else { q };
                Affine::translate(q.x - c.x, q.y - c.y)
            }
            None => {
                let o = 5.0 * self.paste_count as f64;
                Affine::translate(o, o)
            }
        };
        for it in &mut items {
            it.transform(&t);
        }
        self.regroup(&mut items);
        self.checkpoint();
        let start = self.items.len();
        let n = items.len();
        self.items.extend(items);
        self.sel = (start..self.items.len()).collect();
        self.tool = Tool::Select;
        self.status = format!("{n} objeto(s) colado(s)");
        self.changed();
    }

    /// A copy of the selection, a little down-right (keeps the clipboard).
    fn duplicate(&mut self) {
        let mut items: Vec<Item> = self.sorted_sel().into_iter().map(|i| self.items[i].clone()).collect();
        if items.is_empty() {
            return;
        }
        for it in &mut items {
            it.transform(&Affine::translate(5.0, 5.0));
        }
        self.regroup(&mut items);
        self.checkpoint();
        let start = self.items.len();
        self.items.extend(items);
        self.sel = (start..self.items.len()).collect();
        self.status = "Duplicado".into();
        self.changed();
    }

    /// Paste the sewing settings of the first copied shape onto the selected shapes.
    fn paste_attributes(&mut self) {
        let Some(sew) = self.clipboard.iter().find_map(|it| if let Body::Shape(s) = &it.body { Some(s.sew.clone()) } else { None }) else {
            self.status = "Copie primeiro uma forma para colar os atributos".into();
            return;
        };
        let shapes = self.selected_shapes();
        if shapes.is_empty() {
            return;
        }
        self.checkpoint();
        for i in shapes {
            if let Body::Shape(s) = &mut self.items[i].body {
                s.sew = sew.clone();
            }
            self.items[i].touch();
        }
        self.status = "Atributos de costura colados".into();
        self.changed();
    }

    // ------------------------------------------------------------ manual direction

    fn closed_rings(sh: &Shape) -> Vec<Vec<P>> {
        sh.flat().into_iter().filter(|(v, c)| *c && v.len() >= 3).map(|(v, _)| v).collect()
    }

    /// The object an orientation line belongs to: a selected shape it crosses,
    /// else the topmost shape it crosses.
    fn guide_target(&self, a: P, b: P) -> Option<usize> {
        let crosses = |i: usize| matches!(&self.items[i].body, Body::Shape(sh) if self.items[i].visible && crate::guided::guide_crosses(&Self::closed_rings(sh), a, b));
        let sel = self.selected_shapes();
        sel.iter().rev().copied().find(|&i| crosses(i)).or_else(|| (0..self.items.len()).rev().find(|&i| crosses(i)))
    }

    /// Why a line from `a` to `b` can't be added (or moved there): it doesn't
    /// cross an object, or it crosses / lies on another line of that object.
    /// `skip` leaves out the line being moved.
    fn guide_problem(&self, a: P, b: P, skip: Option<(usize, usize)>) -> Option<String> {
        let Some(i) = self.guide_target(a, b) else {
            return Some("atravesse o objeto de borda a borda".into());
        };
        if let Body::Shape(sh) = &self.items[i].body {
            let others: Vec<[P; 2]> = sh.guides.iter().enumerate().filter(|(k, _)| skip != Some((i, *k))).map(|(_, g)| *g).collect();
            if let Some(why) = crate::guided::guide_conflict(&Self::closed_rings(sh), &others, a, b) {
                return Some(why.into());
            }
        }
        None
    }

    /// The line (object, index) still exists?
    fn guide_ok(&self, g: Option<(usize, usize)>) -> Option<(usize, usize)> {
        let (i, k) = g?;
        match self.items.get(i).map(|x| &x.body) {
            Some(Body::Shape(sh)) if k < sh.guides.len() && self.sel.contains(&i) => Some((i, k)),
            _ => None,
        }
    }

    fn add_guide(&mut self, a: P, b: P) {
        let Some(i) = self.guide_target(a, b) else {
            self.status = "A linha precisa atravessar o objeto de uma borda à outra (começar e terminar fora dele)".into();
            return;
        };
        if let Some(why) = self.guide_problem(a, b, None) {
            self.status = format!("Linha não adicionada: {why}");
            return;
        }
        self.checkpoint();
        let mut count = 0;
        if let Body::Shape(sh) = &mut self.items[i].body {
            sh.guides.push([a, b]);
            sh.sew.dir_mode = DirMode::Manual;
            if sh.sew.fill == FillKind::None {
                sh.sew.fill = FillKind::Tatami;
            }
            // the first line also sets the angle used for the underlay
            sh.sew.fill_angle = crate::guided::guide_angle(&sh.guides[0]);
            count = sh.guides.len();
        }
        self.items[i].touch();
        if !self.sel.contains(&i) {
            self.sel = vec![i];
        }
        self.status = format!("Linha de orientação a {:.0}° adicionada ({count} no objeto)", crate::guided::guide_angle(&[a, b]));
        self.changed();
    }

    fn clear_guides(&mut self) {
        let shapes = self.selected_shapes();
        if shapes.is_empty() {
            return;
        }
        self.checkpoint();
        for i in shapes {
            if let Body::Shape(sh) = &mut self.items[i].body {
                sh.guides.clear();
            }
            self.items[i].touch();
        }
        self.status = "Linhas de orientação apagadas".into();
        self.changed();
    }

    /// The orientation line of a selected shape within 8 px of a screen point:
    /// (object, line, distance).
    fn guide_near(&self, rect: Rect, s: Pos2) -> Option<(usize, usize, f32)> {
        let mut best: Option<(usize, usize, f32)> = None;
        for i in self.selected_shapes() {
            if let Body::Shape(sh) = &self.items[i].body {
                for (k, g) in sh.guides.iter().enumerate() {
                    let (a, b) = (self.w2s(rect, g[0]), self.w2s(rect, g[1]));
                    let ab = b - a;
                    let t = ((s - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
                    let d = (a + ab * t).distance(s);
                    if d < 8.0 && best.map_or(true, |x| d < x.2) {
                        best = Some((i, k, d));
                    }
                }
            }
        }
        best
    }

    /// Delete one orientation line.
    fn delete_guide(&mut self, i: usize, k: usize) {
        let Some(Body::Shape(sh)) = self.items.get(i).map(|x| &x.body) else { return };
        if k >= sh.guides.len() {
            return;
        }
        self.checkpoint();
        let mut left = 0;
        if let Body::Shape(sh) = &mut self.items[i].body {
            sh.guides.remove(k);
            if let Some(g) = sh.guides.first() {
                sh.sew.fill_angle = crate::guided::guide_angle(g);
            }
            left = sh.guides.len();
        }
        self.items[i].touch();
        self.guide_sel = None;
        self.guide_hover = None;
        self.status = format!("Linha de orientação {} apagada ({left} restante(s))", k + 1);
        self.changed();
    }

    /// Remove the orientation line of a selected shape nearest a screen point.
    fn remove_guide_near(&mut self, rect: Rect, s: Pos2) -> bool {
        let Some((i, k, _)) = self.guide_near(rect, s) else { return false };
        self.delete_guide(i, k);
        true
    }

    /// Finish moving one end of a line: keep it if it still crosses the
    /// object and doesn't run into another line, else put it back.
    fn finish_guide_end(&mut self, i: usize, k: usize, new: [P; 2]) {
        let Some(Body::Shape(sh)) = self.items.get(i).map(|x| &x.body) else { return };
        let Some(orig) = sh.guides.get(k).copied() else { return };
        if new[0].dist(orig[0]) + new[1].dist(orig[1]) < 1e-6 {
            return;
        }
        let problem = match self.guide_problem(new[0], new[1], Some((i, k))) {
            None if self.guide_target(new[0], new[1]) != Some(i) => Some("a linha passaria para outro objeto".to_string()),
            p => p,
        };
        if let Some(why) = problem {
            self.status = format!("Linha não alterada: {why}");
            return;
        }
        self.checkpoint();
        if let Body::Shape(sh) = &mut self.items[i].body {
            sh.guides[k] = new;
            sh.sew.fill_angle = crate::guided::guide_angle(&sh.guides[0]);
        }
        self.items[i].touch();
        self.status = format!("Linha {} agora a {:.0}°", k + 1, crate::guided::guide_angle(&new));
        self.changed();
    }

    // ------------------------------------------------------------ groups

    /// Indices of the objects that go with `i` (its whole group).
    fn members(&self, i: usize) -> Vec<usize> {
        match self.items.get(i).and_then(|x| x.group) {
            Some(g) => (0..self.items.len()).filter(|&j| self.items[j].group == Some(g)).collect(),
            None => vec![i],
        }
    }

    fn expand_groups(&mut self) {
        let mut out = Vec::new();
        for &i in &self.sel {
            for m in self.members(i) {
                if !out.contains(&m) {
                    out.push(m);
                }
            }
        }
        self.sel = out;
    }

    fn group_selected(&mut self) {
        let s = self.sorted_sel();
        if s.len() < 2 {
            self.status = "Selecione dois ou mais objetos para agrupar".into();
            return;
        }
        self.checkpoint();
        let id = self.items.iter().filter_map(|i| i.group).max().unwrap_or(0) + 1;
        for &i in &s {
            self.items[i].group = Some(id);
        }
        self.status = format!("{} objetos agrupados", s.len());
        self.changed();
    }

    /// Ungroup; a single stitch object with several colours is split by colour.
    fn ungroup_selected(&mut self) {
        let s = self.sorted_sel();
        if s.iter().any(|&i| self.items[i].group.is_some()) {
            self.checkpoint();
            for &i in &s {
                self.items[i].group = None;
            }
            self.status = "Desagrupado: cada objeto pode ser editado sozinho".into();
            self.changed();
        } else if s.iter().any(|&i| matches!(&self.items[i].body, Body::Stitches(r) if r.len() > 1)) {
            self.divide_by_color();
        } else {
            self.status = "Nada para desagrupar".into();
        }
    }

    /// Split each selected stitch object into one object per colour block.
    fn divide_by_color(&mut self) {
        let s = self.sorted_sel();
        let plan: Vec<usize> = s.into_iter().filter(|&i| matches!(&self.items[i].body, Body::Stitches(r) if r.len() > 1)).collect();
        if plan.is_empty() {
            self.status = "Selecione um bordado com várias cores".into();
            return;
        }
        self.checkpoint();
        let mut new_sel: Vec<usize> = Vec::new();
        for &i in plan.iter().rev() {
            let Body::Stitches(runs) = &self.items[i].body else { continue };
            let base = self.items[i].name.clone();
            let vis = self.items[i].visible;
            let parts: Vec<Item> = runs
                .iter()
                .enumerate()
                .map(|(k, r)| {
                    let mut it = Item::stitches(format!("{base} {} ({})", k + 1, threads::name(r.color)), vec![r.clone()]);
                    it.visible = vis;
                    it
                })
                .collect();
            let n = parts.len();
            self.items.splice(i..i + 1, parts);
            for x in new_sel.iter_mut() {
                *x += n - 1;
            }
            new_sel.extend(i..i + n);
        }
        self.status = format!("Dividido em {} objetos por cor", new_sel.len());
        self.sel = new_sel;
        self.changed();
    }

    // ------------------------------------------------------------ arrange

    /// Selected objects as units that move together (a group is one unit).
    fn sel_units(&self) -> Vec<Vec<usize>> {
        let mut units: Vec<Vec<usize>> = Vec::new();
        for i in self.sorted_sel() {
            if units.iter().any(|u| u.contains(&i)) {
                continue;
            }
            let m: Vec<usize> = self.members(i).into_iter().filter(|j| self.sel.contains(j)).collect();
            units.push(if m.is_empty() { vec![i] } else { m });
        }
        units
    }

    /// 0 left, 1 centre, 2 right, 3 top, 4 middle, 5 bottom.
    fn align(&mut self, how: u8) {
        let units = self.sel_units();
        if units.len() < 2 {
            self.status = "Selecione dois ou mais objetos para alinhar".into();
            return;
        }
        let all = self.sel_bbox();
        self.checkpoint();
        for u in units {
            let mut b = BBox::empty();
            for &i in &u {
                b.union(&self.items[i].bbox());
            }
            let (dx, dy) = match how {
                0 => (all.min.x - b.min.x, 0.0),
                1 => (all.center().x - b.center().x, 0.0),
                2 => (all.max.x - b.max.x, 0.0),
                3 => (0.0, all.min.y - b.min.y),
                4 => (0.0, all.center().y - b.center().y),
                _ => (0.0, all.max.y - b.max.y),
            };
            for &i in &u {
                self.items[i].transform(&Affine::translate(dx, dy));
            }
        }
        self.changed();
    }

    /// Sewing order: 0 sew first, 1 earlier, 2 later, 3 sew last.
    fn order_move(&mut self, how: u8) {
        let s = self.sorted_sel();
        if s.is_empty() {
            return;
        }
        if how == 1 && s.iter().enumerate().all(|(k, &i)| i == k) {
            return;
        }
        if how == 2 {
            let off = self.items.len().saturating_sub(s.len());
            if s.iter().enumerate().all(|(k, &i)| i == off + k) {
                return;
            }
        }
        self.checkpoint();
        match how {
            0 | 3 => {
                let mut picked = Vec::new();
                for &i in s.iter().rev() {
                    picked.push(self.items.remove(i));
                }
                picked.reverse();
                let n = picked.len();
                if how == 0 {
                    self.items.splice(0..0, picked);
                    self.sel = (0..n).collect();
                } else {
                    let start = self.items.len();
                    self.items.extend(picked);
                    self.sel = (start..start + n).collect();
                }
            }
            1 => {
                let mut sel = s.clone();
                for k in 0..sel.len() {
                    let i = sel[k];
                    if i > 0 && !sel.contains(&(i - 1)) {
                        self.items.swap(i, i - 1);
                        sel[k] = i - 1;
                    }
                }
                self.sel = sel;
            }
            _ => {
                let mut sel = s.clone();
                for k in (0..sel.len()).rev() {
                    let i = sel[k];
                    if i + 1 < self.items.len() && !sel.contains(&(i + 1)) {
                        self.items.swap(i, i + 1);
                        sel[k] = i + 1;
                    }
                }
                self.sel = sel;
            }
        }
        self.changed();
    }

    fn transform_selected(&mut self, t: Affine) {
        if self.sel.is_empty() {
            return;
        }
        self.checkpoint();
        for &i in &self.sel {
            if let Some(it) = self.items.get_mut(i) {
                it.transform(&t);
            }
        }
        self.changed();
    }

    fn sel_bbox(&self) -> BBox {
        let mut b = BBox::empty();
        for &i in &self.sel {
            if let Some(it) = self.items.get(i) {
                b.union(&it.bbox());
            }
        }
        b
    }

    fn add_items(&mut self, mut new: Vec<Item>, fit: bool) {
        if new.is_empty() {
            return;
        }
        self.checkpoint();
        let mut b = BBox::empty();
        for it in &new {
            b.union(&it.bbox());
        }
        if b.is_valid() && fit {
            let c = b.center();
            let s = ((self.hoop.w * 0.9) / b.w().max(0.1)).min((self.hoop.h * 0.9) / b.h().max(0.1)).min(1.0);
            let t = Affine { a: s, b: 0.0, c: 0.0, d: s, e: -c.x * s, f: -c.y * s };
            for it in &mut new {
                it.transform(&t);
            }
        }
        let start = self.items.len();
        self.items.extend(new);
        self.sel = (start..self.items.len()).collect();
        self.tool = Tool::Select;
        self.changed();
    }

    fn new_doc(&mut self) {
        self.checkpoint();
        self.items.clear();
        self.sel.clear();
        self.node_sel = None;
        self.doc_name = "Sem título".into();
        self.project_path = None;
        self.guides = RulerGuides::default();
        self.trims = self.default_trims;
        self.tecido = Tecido::Medio;
        self.cache.set_tecido(self.tecido);
        if self.hoop != self.default_hoop {
            self.hoop = self.default_hoop;
            self.fit_pending = true;
        }
        self.changed();
        self.edits_saved = self.edits;
        self.edits_copied = self.edits;
        self.remove_recovery();
    }

    fn rebuild(&mut self) {
        if !self.dirty {
            return;
        }
        self.cache.set_tecido(self.tecido);
        self.runs = stitch::build_runs(&self.items, &mut self.cache, &self.trims);
        self.stream = stitch::to_stream(&self.runs);
        self.cuts = render::cut_points(&self.stream);
        if !self.sim_playing {
            self.sim_pos = f64::MAX;
        }
        self.dirty = false;
    }

    fn selected_shapes(&self) -> Vec<usize> {
        self.sel.iter().copied().filter(|i| matches!(self.items.get(*i).map(|x| &x.body), Some(Body::Shape(_)))).collect()
    }

    /// Copy the fields that changed between `old` and `new` to every selected shape.
    fn apply_sewing(&mut self, old: &Sewing, new: &Sewing, undo_step: bool) {
        let shapes = self.selected_shapes();
        if shapes.is_empty() {
            self.defaults = new.clone();
            return;
        }
        if undo_step {
            self.checkpoint();
        }
        for i in shapes {
            if let Body::Shape(s) = &mut self.items[i].body {
                let d = &mut s.sew;
                macro_rules! upd {
                    ($($f:ident),*) => {
                        $( if old.$f != new.$f { d.$f = new.$f; } )*
                    };
                }
                upd!(line, line_color, fill, fill_color, run_pitch, satin_width, satin_density, fill_density, fill_angle, fill_stitch_len, underlay, pull_comp, dir_mode, skip_under);
            }
            self.items[i].touch();
        }
        self.defaults = new.clone();
        self.changed();
    }

    // ------------------------------------------------------------ files

    pub fn open_file(&mut self, path: PathBuf) {
        self.welcome_open = false;
        self.items.clear();
        self.sel.clear();
        self.open_path(path);
        self.undo.clear();
        self.edits_saved = self.edits;
        self.edits_copied = self.edits;
        if !self.recoveries.is_empty() {
            self.recovery_open = true;
        }
    }

    /// Open a file picked in the start window: it takes the place of the untouched
    /// sample design instead of being added to it.
    fn open_from_start(&mut self, path: PathBuf) {
        if self.edits != 0 {
            self.open_path(path);
            return;
        }
        let (items, name, hoop) = (std::mem::take(&mut self.items), self.doc_name.clone(), self.hoop);
        self.sel.clear();
        self.doc_name = "Sem título".into();
        self.hoop = self.welcome_hoop;
        self.fit_pending = true;
        self.open_path(path);
        if self.items.is_empty() && self.trace_dlg.is_none() && self.colors_dlg.is_none() && self.project_path.is_none() {
            // nothing was opened: keep the sample (the status line says why)
            self.items = items;
            self.doc_name = name;
            self.hoop = hoop;
            self.dirty = true;
            return;
        }
        self.undo.clear();
        self.dirty = true;
        self.edits_saved = self.edits;
        self.edits_copied = self.edits;
    }

    fn add_loaded(&mut self, l: Loaded, name: String, path: &Path) {
        let n: usize = l.runs.iter().map(|r| r.segs.iter().map(|s| s.len()).sum::<usize>()).sum();
        self.status = format!("Bordado {} aberto: {} pontos, {} cores", l.version, n, l.runs.len());
        let first = self.items.is_empty();
        // one object per colour block, grouped (Ctrl+Shift+G ungroups)
        let gid = self.items.iter().filter_map(|i| i.group).max().unwrap_or(0) + 1;
        let multi = l.runs.len() > 1;
        let parts: Vec<Item> = l
            .runs
            .into_iter()
            .enumerate()
            .map(|(k, r)| {
                let label = if multi { format!("{name} {} ({})", k + 1, threads::name(r.color)) } else { name.clone() };
                let mut it = Item::stitches(label, vec![r]);
                it.group = multi.then_some(gid);
                it
            })
            .collect();
        self.add_items(parts, false);
        if first {
            self.doc_name = name;
        }
        self.fit_pending = true;
        if !path.as_os_str().is_empty() {
            self.add_recent(path);
        }
    }

    fn open_image(&mut self, rgba: image::RgbaImage, name: String) {
        let tex = self.make_texture(&rgba, "trace");
        let aspect = rgba.height() as f64 / rgba.width().max(1) as f64;
        let mut opts = trace::TraceOpts::default();
        opts.width_mm = (self.hoop.w * 0.8).min(self.hoop.h * 0.8 / aspect.max(0.01)).round();
        self.trace_dlg = Some(TraceDlg { img: rgba, tex, opts, name });
    }

    fn find_scan_tool(&mut self) -> Option<scan::ScanTool> {
        #[cfg(test)]
        if let Some(ov) = self.scan_override.take() {
            return ov;
        }
        scan::find_tool()
    }

    fn start_scan(&mut self) {
        if self.scan_rx.is_some() {
            self.status = "Lendo do scanner…".into();
            return;
        }
        match self.find_scan_tool() {
            None => {
                self.status = "Nenhum programa de scanner encontrado. Instale o scanimage (SANE) ou um programa de digitalização.".into();
            }
            Some(scan::ScanTool::Cli(path)) => {
                let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
                let out = std::env::temp_dir().join(format!("openstitch-scan-{}-{ms}.png", std::process::id()));
                let (tx, rx) = std::sync::mpsc::channel();
                let wake = self.ctx.clone();
                self.scan_rx = Some(rx);
                self.status = "Lendo do scanner…".into();
                std::thread::spawn(move || {
                    let res = scan::scan_to_png(&path, &out, 150).map(|()| out);
                    let _ = tx.send(res);
                    wake.request_repaint();
                });
            }
            Some(scan::ScanTool::Gui(path, name)) => match scan::open_gui(&path) {
                Ok(()) => {
                    self.status = format!("Abrimos o {name}. Salve a imagem digitalizada e use Importar para trazê-la.");
                }
                Err(e) => {
                    self.status = e;
                }
            },
        }
    }

    fn scan_poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.scan_rx else { return };
        match rx.try_recv() {
            Ok(res) => {
                self.scan_rx = None;
                match res {
                    Ok(path) => {
                        let loaded = std::fs::read(&path)
                            .map_err(|e| format!("Não foi possível ler a imagem do scanner: {e}"))
                            .and_then(|d| image::load_from_memory(&d).map_err(|e| format!("Erro na imagem do scanner: {e}")));
                        let _ = std::fs::remove_file(&path);
                        match loaded {
                            Ok(img) => {
                                self.open_image(img.to_rgba8(), "Imagem do scanner".into());
                                self.status = "Imagem lida do scanner".into();
                            }
                            Err(e) => self.status = e,
                        }
                    }
                    Err(e) => self.status = e,
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(200));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.scan_rx = None;
                self.status = "Leitura do scanner interrompida".into();
            }
        }
    }

    fn open_path(&mut self, path: PathBuf) {
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "importado".into());
        let data = match std::fs::read(&path) {
            Ok(d) => d,
            Err(e) => {
                self.status = format!("Não foi possível ler {}: {e}", path.display());
                return;
            }
        };
        if let Some(fmt) = Format::from_ext(&ext) {
            match formats::read(fmt, &data, self.dst.saltos_corte) {
                Ok(l) if l.colors_known => self.add_loaded(l, name, &path),
                Ok(l) => {
                    let colors = l.runs.iter().map(|r| r.color).collect();
                    self.colors_dlg = Some(ColorsDlg {
                        data,
                        format: fmt,
                        name,
                        path,
                        loaded: l,
                        colors,
                        picking: None,
                        cut_jumps: self.dst.saltos_corte,
                    });
                }
                Err(e) => self.status = format!("Erro no {}: {e}", fmt.label()),
            }
            return;
        }
        match ext.as_str() {
            "svg" => match svgimp::import(&data) {
                Ok(items) => {
                    self.status = format!("SVG importado: {} formas", items.len());
                    self.add_items(items, true);
                    self.add_recent(&path);
                }
                Err(e) => self.status = format!("Erro no SVG: {e}"),
            },
            "wmf" | "emf" => {
                let res = if ext == "wmf" { vector::wmf_to_svg(&data) } else { vector::emf_to_svg(&data) };
                match res.and_then(|svg| svgimp::import(svg.as_bytes())) {
                    Ok(items) => {
                        self.status = format!("{} importado: {} formas", ext.to_uppercase(), items.len());
                        self.add_items(items, true);
                        self.add_recent(&path);
                    }
                    Err(e) => self.status = format!("Erro no {}: {e}", ext.to_uppercase()),
                }
            }
            "png" | "jpg" | "jpeg" | "bmp" | "gif" | "tif" | "tiff" | "webp" => match image::load_from_memory(&data) {
                Ok(img) => {
                    self.open_image(img.to_rgba8(), name);
                    self.add_recent(&path);
                }
                Err(e) => self.status = format!("Erro na imagem: {e}"),
            },
            "bordado" | "json" => match serde_json::from_slice::<Project>(&data) {
                Ok(p) => {
                    self.checkpoint();
                    threads::load_project(&p.linhas);
                    self.tecido = p.tecido;
                    self.cache.set_tecido(self.tecido);
                    self.items = p.items;
                    for it in &mut self.items {
                        it.touch();
                    }
                    self.hoop = p.hoop;
                    self.guides = p.guias;
                    self.trims = p.cortes.clamped();
                    self.sel.clear();
                    self.doc_name = name;
                    self.project_path = Some(path.clone());
                    self.fit_pending = true;
                    self.changed();
                    self.edits_saved = self.edits;
                    self.edits_copied = self.edits;
                    self.remove_recovery();
                    self.add_recent(&path);
                    self.status = format!("Projeto aberto: {}", path.display());
                }
                Err(e) => self.status = format!("Erro no projeto: {e}"),
            },
            _ => self.status = "Tipo de arquivo não suportado".into(),
        }
    }

    fn load_template(&mut self, path: &std::path::Path, above: bool) {
        match image::open(path) {
            Ok(img) => {
                let rgba = img.to_rgba8();
                let aspect = rgba.height() as f64 / rgba.width().max(1) as f64;
                let tex = self.make_texture(&rgba, "template");
                let width_mm = (self.hoop.w * 0.9).min(self.hoop.h * 0.9 / aspect.max(0.01));
                self.template = Some(Template { tex, aspect, center: p(0.0, 0.0), width_mm, opacity: 0.5, visible: true, above });
                self.status = "Modelo de fundo aberto: desenhe por cima com as ferramentas".into();
            }
            Err(e) => self.status = format!("Erro na imagem: {e}"),
        }
    }

    fn make_texture(&self, img: &image::RgbaImage, name: &str) -> egui::TextureHandle {
        let max = 1600;
        let img = if img.width() > max || img.height() > max {
            let s = max as f64 / img.width().max(img.height()) as f64;
            image::imageops::resize(img, ((img.width() as f64 * s) as u32).max(1), ((img.height() as f64 * s) as u32).max(1), image::imageops::FilterType::Triangle)
        } else {
            img.clone()
        };
        let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
        self.ctx.load_texture(name, ci, egui::TextureOptions::LINEAR)
    }

    fn save_to(&mut self, purpose: Purpose, path: PathBuf) {
        self.rebuild();
        let fmt = match purpose {
            Purpose::ExportPes => Some(Format::Pes),
            Purpose::Export(f) => Some(f),
            _ => None,
        };
        let res = match purpose {
            Purpose::SaveProject => {
                let p = self.project();
                serde_json::to_vec_pretty(&p).map_err(|e| e.to_string()).and_then(|d| std::fs::write(&path, d).map_err(|e| e.to_string()))
            }
            _ => match fmt {
                Some(f) => formats::write(f, &self.runs, &self.doc_name, &self.dst)
                    .and_then(|d| std::fs::write(&path, d).map_err(|e| e.to_string())),
                None => Ok(()),
            },
        };
        match res {
            Ok(()) => {
                if purpose == Purpose::SaveProject {
                    self.project_path = Some(path.clone());
                    if let Some(s) = path.file_stem() {
                        self.doc_name = s.to_string_lossy().to_string();
                    }
                    self.edits_saved = self.edits;
                    self.edits_copied = self.edits;
                    self.remove_recovery();
                    self.add_recent(&path);
                }
                let mut status = format!("Salvo: {}", path.display());
                if let Some(f) = fmt {
                    let mut notes = Vec::new();
                    if let Some(w) = formats::warning(f, &self.runs) {
                        notes.push(w);
                    }
                    if !f.has_colors() {
                        notes.push("o arquivo não guarda as cores: anote a ordem delas".into());
                    }
                    if !notes.is_empty() {
                        status.push_str(" — ");
                        status.push_str(&notes.join("; "));
                    }
                }
                self.status = status;
            }
            Err(e) => self.status = format!("Erro ao salvar: {e}"),
        }
    }

    // ------------------------------------------------------------ coordinates

    fn w2s(&self, r: Rect, q: P) -> Pos2 {
        r.center() + self.pan + egui::vec2(q.x as f32 * self.zoom, q.y as f32 * self.zoom)
    }
    fn s2w(&self, r: Rect, s: Pos2) -> P {
        let v = s - r.center() - self.pan;
        p((v.x / self.zoom) as f64, (v.y / self.zoom) as f64)
    }
    fn snap_pt(&self, q: P) -> P {
        measure::snap_point(q, self.snap.then_some(self.grid_mm / 2.0), self.guide_snap().as_ref())
    }
    /// The guide lines points should touch, with how close (mm) they must come.
    fn guide_snap(&self) -> Option<(RulerGuides, f64)> {
        (self.snap_guides && self.show_guides && !self.guides.is_empty()).then(|| (self.guides.clone(), measure::SNAP_PX / self.zoom as f64))
    }
    /// Screen points per mm at 100% zoom (after calibration).
    fn base_zoom(&self) -> f32 {
        (measure::BASE_PX_PER_MM * self.screen_scale) as f32
    }
    /// A measuring end: an outline point of a visible object when one is
    /// close, else the grid and guide lines.
    fn measure_point(&self, rect: Rect, q: P) -> P {
        let s = self.w2s(rect, q);
        let mut best: Option<(f32, P)> = None;
        for it in self.items.iter().filter(|i| i.visible) {
            if let Body::Shape(sh) = &it.body {
                for n in sh.paths.iter().flat_map(|sp| sp.nodes.iter()) {
                    let d = self.w2s(rect, n.p).distance(s);
                    if d < MEASURE_SNAP_PX as f32 && best.map_or(true, |b| d < b.0) {
                        best = Some((d, n.p));
                    }
                }
            }
        }
        best.map(|b| b.1).unwrap_or_else(|| self.snap_pt(q))
    }
    fn fit(&mut self, r: Rect) {
        let mut b = BBox { min: p(-self.hoop.w / 2.0, -self.hoop.h / 2.0), max: p(self.hoop.w / 2.0, self.hoop.h / 2.0) };
        let st = stitch::stats(&self.runs);
        if st.bbox.is_valid() {
            b.union(&st.bbox);
        }
        self.zoom = ((r.width() - 70.0) / b.w() as f32).min((r.height() - 70.0) / b.h() as f32).max(0.2);
        let c = b.center();
        self.pan = -egui::vec2(c.x as f32, c.y as f32) * self.zoom + egui::vec2(9.0, 9.0);
    }

    fn handles(&self, r: Rect, b: &BBox) -> [Pos2; 9] {
        let a = self.w2s(r, b.min) - egui::vec2(6.0, 6.0);
        let z = self.w2s(r, b.max) + egui::vec2(6.0, 6.0);
        let mx = (a.x + z.x) / 2.0;
        let my = (a.y + z.y) / 2.0;
        [
            Pos2::new(a.x, a.y),
            Pos2::new(mx, a.y),
            Pos2::new(z.x, a.y),
            Pos2::new(z.x, my),
            Pos2::new(z.x, z.y),
            Pos2::new(mx, z.y),
            Pos2::new(a.x, z.y),
            Pos2::new(a.x, my),
            Pos2::new(mx, a.y - 22.0),
        ]
    }

    fn hit_item(&self, q: P) -> Option<usize> {
        let tol = (5.0 / self.zoom) as f64;
        (0..self.items.len()).rev().find(|&i| self.items[i].visible && !self.items[i].locked && self.items[i].hit(q, tol))
    }

    /// Objects that can be picked (visible and not locked).
    fn pickable(&self) -> Vec<usize> {
        (0..self.items.len()).filter(|&i| self.items[i].visible && !self.items[i].locked).collect()
    }

    /// The shape the rectangle / ellipse / arc tool makes in the box from
    /// `a` to `b`, with its name.
    fn new_shape(&self, a: P, b: P) -> (Shape, &'static str) {
        let c = (a + b) * 0.5;
        let (w, h) = ((b.x - a.x).abs().max(0.5), (b.y - a.y).abs().max(0.5));
        let sew = self.defaults.clone();
        match self.tool {
            Tool::Rect => {
                let prm = Param::new(Prim::RoundRect { w, h, r: self.corner_r.min(w.min(h) / 2.0) }, c);
                (Shape::from_param(prm, sew), if self.corner_r > 0.0 { "Retângulo arredondado" } else { "Retângulo" })
            }
            Tool::Arc => {
                let prm = Param::new(Prim::Arc { rx: w / 2.0, ry: h / 2.0, start: self.arc_start, end: self.arc_end, kind: self.arc_kind }, c);
                let mut sh = Shape::from_param(prm, sew);
                if !sh.is_closed() {
                    sh.sew.fill = FillKind::None;
                    if sh.sew.line == LineKind::None {
                        sh.sew.line = LineKind::Running;
                    }
                }
                (sh, self.arc_kind.label())
            }
            _ => (Shape::new(vec![ellipse_path(c, w / 2.0, h / 2.0)], sew), "Elipse"),
        }
    }

    /// The pencil was let go: smooth the trail into an outline. It closes
    /// when "Fechar" is on or when it ends near where it began.
    fn finish_pencil(&mut self, trail: &[P]) {
        if trail.len() < 2 {
            return;
        }
        let near = trail[0].dist(trail[trail.len() - 1]) < (8.0 / self.zoom) as f64;
        let closed = (self.pencil_close || near) && trail.len() >= 3;
        let Some(sp) = prims::smooth_trail(trail, closed, PENCIL_SMOOTH_MM) else {
            self.status = "Lápis: o traço ficou curto demais".into();
            return;
        };
        let mut sew = self.defaults.clone();
        if !closed {
            sew.fill = FillKind::None;
            if sew.line == LineKind::None {
                sew.line = LineKind::Running;
            }
        }
        let n = sp.nodes.len();
        self.checkpoint();
        self.items.push(Item::shape(format!("Lápis {}", self.items.len() + 1), Shape::new(vec![sp], sew)));
        self.sel = vec![self.items.len() - 1];
        self.changed();
        self.status = format!("Traço {} com {n} pontos (Editar pontos ajusta)", if closed { "fechado" } else { "aberto" });
    }

    /// Pick every point (of any unlocked visible shape) for which `inside`
    /// holds; their objects join the selection.
    fn pick_nodes(&mut self, inside: impl Fn(P) -> bool, add: bool) {
        let mut found = Vec::new();
        for i in self.pickable() {
            if let Body::Shape(sh) = &self.items[i].body {
                for (si, sp) in sh.paths.iter().enumerate() {
                    for (ni, n) in sp.nodes.iter().enumerate() {
                        if inside(n.p) {
                            found.push((i, si, ni));
                        }
                    }
                }
            }
        }
        if !add {
            self.nodes_sel.clear();
        }
        for f in found {
            if !self.nodes_sel.contains(&f) {
                self.nodes_sel.push(f);
            }
            if !self.sel.contains(&f.0) {
                self.sel.push(f.0);
            }
        }
        self.node_sel = self.nodes_sel.last().copied();
        let objs: std::collections::BTreeSet<usize> = self.nodes_sel.iter().map(|x| x.0).collect();
        self.status = if self.nodes_sel.is_empty() {
            "Nenhum ponto dentro da área".into()
        } else {
            format!("{} ponto(s) em {} objeto(s): arraste um deles, use as setas ou Delete", self.nodes_sel.len(), objs.len())
        };
    }

    /// Move the points picked together (or the single picked point).
    fn move_nodes(&mut self, dx: f64, dy: f64) {
        let picked: Vec<(usize, usize, usize)> = if !self.nodes_sel.is_empty() { self.nodes_sel.clone() } else { self.node_sel.into_iter().collect() };
        if picked.is_empty() {
            return;
        }
        self.checkpoint();
        let d = p(dx, dy);
        for &(it, si, ni) in &picked {
            if let Some(Body::Shape(sh)) = self.items.get_mut(it).map(|i| &mut i.body) {
                if let Some(n) = sh.paths.get_mut(si).and_then(|s| s.nodes.get_mut(ni)) {
                    n.p = n.p + d;
                    n.cin = n.cin + d;
                    n.cout = n.cout + d;
                }
            }
        }
        for it in picked.iter().map(|x| x.0).collect::<std::collections::BTreeSet<_>>() {
            if let Some(i) = self.items.get_mut(it) {
                i.touch();
            }
        }
        self.changed();
    }

    /// Delete every point picked together; lines left with fewer than two
    /// points go, and objects left with no lines go too.
    fn delete_nodes(&mut self) {
        let mut picked = std::mem::take(&mut self.nodes_sel);
        if picked.is_empty() {
            return;
        }
        self.checkpoint();
        picked.sort_unstable();
        picked.dedup();
        let mut emptied = Vec::new();
        for &(it, si, ni) in picked.iter().rev() {
            if let Some(Body::Shape(sh)) = self.items.get_mut(it).map(|i| &mut i.body) {
                if let Some(sp) = sh.paths.get_mut(si) {
                    if ni < sp.nodes.len() {
                        sp.nodes.remove(ni);
                    }
                }
            }
        }
        let touched: std::collections::BTreeSet<usize> = picked.iter().map(|x| x.0).collect();
        for &it in &touched {
            if let Some(Body::Shape(sh)) = self.items.get_mut(it).map(|i| &mut i.body) {
                sh.paths.retain(|sp| sp.nodes.len() >= 2);
                for sp in sh.paths.iter_mut() {
                    if sp.closed && sp.nodes.len() < 3 {
                        sp.closed = false;
                    }
                }
                if sh.paths.is_empty() {
                    emptied.push(it);
                }
            }
            if let Some(i) = self.items.get_mut(it) {
                i.touch();
            }
        }
        for &it in emptied.iter().rev() {
            self.items.remove(it);
        }
        if !emptied.is_empty() {
            self.sel.clear();
        }
        self.node_sel = None;
        self.changed();
        self.status = format!("{} ponto(s) apagado(s)", picked.len());
    }

    fn hit_node(&self, r: Rect, s: Pos2) -> Option<(usize, usize, usize, u8)> {
        if let Some((it, sp, nd)) = self.node_sel {
            if let Some(Body::Shape(sh)) = self.items.get(it).map(|i| &i.body) {
                if let Some(n) = sh.paths.get(sp).and_then(|x| x.nodes.get(nd)) {
                    if n.has_in() && self.w2s(r, n.cin).distance(s) < 7.0 {
                        return Some((it, sp, nd, 1));
                    }
                    if n.has_out() && self.w2s(r, n.cout).distance(s) < 7.0 {
                        return Some((it, sp, nd, 2));
                    }
                }
            }
        }
        for &it in self.sel.iter().rev() {
            if let Some(Body::Shape(sh)) = self.items.get(it).map(|i| &i.body) {
                for (si, sp) in sh.paths.iter().enumerate() {
                    for (ni, n) in sp.nodes.iter().enumerate() {
                        if self.w2s(r, n.p).distance(s) < 7.0 {
                            return Some((it, si, ni, 0));
                        }
                    }
                }
            }
        }
        None
    }

    // ------------------------------------------------------------ node edits

    fn insert_node_at(&mut self, q: P) -> bool {
        let tol = (6.0 / self.zoom) as f64;
        for it in self.sel.clone() {
            let Some(Body::Shape(sh)) = self.items.get(it).map(|i| &i.body) else { continue };
            let mut best: Option<(usize, usize, f64, f64)> = None;
            for (si, sp) in sh.paths.iter().enumerate() {
                for k in 0..sp.seg_count() {
                    let (a, b, c, d) = sp.seg(k);
                    for step in 1..50 {
                        let t = step as f64 / 50.0;
                        let dist = cubic(a, b, c, d, t).dist(q);
                        if dist < tol && best.map_or(true, |x| dist < x.3) {
                            best = Some((si, k, t, dist));
                        }
                    }
                }
            }
            if let Some((si, k, t, _)) = best {
                self.checkpoint();
                if let Body::Shape(sh) = &mut self.items[it].body {
                    let sp = &mut sh.paths[si];
                    let line = sp.seg_is_line(k);
                    let (a, b, c, d) = sp.seg(k);
                    let n = sp.nodes.len();
                    if line {
                        sp.nodes.insert(k + 1, Node::corner(a.lerp(d, t)));
                    } else {
                        let (ab, abc, m, bcd, cd) = split_cubic(a, b, c, d, t);
                        sp.nodes[k].cout = ab;
                        sp.nodes[(k + 1) % n].cin = cd;
                        sp.nodes.insert(k + 1, Node { p: m, cin: abc, cout: bcd });
                    }
                    self.node_sel = Some((it, si, k + 1));
                }
                self.items[it].touch();
                self.changed();
                return true;
            }
        }
        false
    }

    fn delete_node(&mut self) {
        let Some((it, si, ni)) = self.node_sel else { return };
        self.checkpoint();
        let mut remove_item = false;
        if let Some(Body::Shape(sh)) = self.items.get_mut(it).map(|i| &mut i.body) {
            if let Some(sp) = sh.paths.get_mut(si) {
                if ni < sp.nodes.len() {
                    sp.nodes.remove(ni);
                }
                if sp.nodes.len() < 2 {
                    sh.paths.remove(si);
                }
            }
            remove_item = sh.paths.is_empty();
        }
        if remove_item {
            self.items.remove(it);
            self.sel.clear();
        } else if let Some(i) = self.items.get_mut(it) {
            i.touch();
        }
        self.node_sel = None;
        self.changed();
    }

    fn edit_node(&mut self, f: impl Fn(&mut SubPath, usize)) {
        let Some((it, si, ni)) = self.node_sel else {
            self.status = "Escolha um ponto com a ferramenta Editar pontos".into();
            return;
        };
        self.checkpoint();
        if let Some(Body::Shape(sh)) = self.items.get_mut(it).map(|i| &mut i.body) {
            if let Some(sp) = sh.paths.get_mut(si) {
                if ni < sp.nodes.len() {
                    f(sp, ni);
                }
            }
        }
        if let Some(i) = self.items.get_mut(it) {
            i.touch();
        }
        self.changed();
    }

    fn finish_pen(&mut self, close: bool) {
        let mut nodes = std::mem::take(&mut self.pen);
        if nodes.len() >= 2 && nodes[nodes.len() - 1].p.dist(nodes[nodes.len() - 2].p) < 1e-6 {
            nodes.pop();
        }
        if nodes.len() < 2 {
            return;
        }
        let closed = close && nodes.len() >= 3;
        let mut sew = self.defaults.clone();
        if !closed {
            sew.fill = FillKind::None;
            if sew.line == LineKind::None {
                sew.line = LineKind::Running;
            }
        }
        let n = self.items.len() + 1;
        self.checkpoint();
        self.items.push(Item::shape(format!("Forma {n}"), Shape::new(vec![SubPath { nodes, closed }], sew)));
        self.sel = vec![self.items.len() - 1];
        self.changed();
    }

    fn convert_to_stitches(&mut self) {
        let shapes = self.selected_shapes();
        if shapes.is_empty() {
            self.status = "Selecione uma forma para converter".into();
            return;
        }
        self.checkpoint();
        for i in shapes {
            let parts = stitch::item_parts(&self.items[i]);
            let runs = parts.into_iter().map(|(color, segs)| Run::new(color, segs)).collect();
            let name = format!("{} (pontos)", self.items[i].name);
            let vis = self.items[i].visible;
            self.items[i] = Item::stitches(name, runs);
            self.items[i].visible = vis;
        }
        self.changed();
    }

    fn optimize_order(&mut self) {
        let order = ops::color_order(&self.items);
        self.apply_color_order(&order);
    }

    /// Group objects stably by the given colour order, keeping one undo step
    /// only when something actually changed.
    fn apply_color_order(&mut self, order: &[u8]) {
        let unique_revs = {
            let mut r: Vec<u64> = self.items.iter().map(|i| i.rev).collect();
            r.sort_unstable();
            r.dedup();
            r.len() == self.items.len()
        };
        let sel_revs: Vec<u64> = if unique_revs {
            self.sel.iter().filter_map(|&i| self.items.get(i).map(|x| x.rev)).collect()
        } else {
            Vec::new()
        };
        let before = self.items.clone();
        match ops::group_by_color(&mut self.items, order) {
            None => {
                self.status = "A ordem já está agrupada por cor".into();
            }
            Some(n) => {
                let after = std::mem::replace(&mut self.items, before);
                self.checkpoint();
                self.items = after;
                if unique_revs {
                    self.sel = (0..self.items.len()).filter(|&i| sel_revs.contains(&self.items[i].rev)).collect();
                } else {
                    self.sel.clear();
                }
                self.node_sel = None;
                self.changed();
                self.status = if n > 0 {
                    format!("Ordem agrupada por cor, mantendo a ordem dentro de cada cor; confira: {n} objeto(s) sobreposto(s) podem ter mudado de frente para trás")
                } else {
                    "Ordem agrupada por cor, mantendo a ordem dentro de cada cor".into()
                };
            }
        }
    }

    /// Split every selected compound shape into its separate pieces.
    fn break_apart(&mut self) {
        let shapes = self.selected_shapes();
        let mut plan: Vec<(usize, Vec<Shape>)> = Vec::new();
        for i in shapes {
            if let Body::Shape(sh) = &self.items[i].body {
                let parts = sh.split();
                if parts.len() > 1 {
                    plan.push((i, parts));
                }
            }
        }
        if plan.is_empty() {
            self.status = "Nada para separar: a forma já é um único objeto".into();
            return;
        }
        self.checkpoint();
        let mut new_sel = Vec::new();
        let mut total = 0;
        plan.sort_by_key(|p| std::cmp::Reverse(p.0));
        for (i, parts) in plan {
            let base = self.items[i].name.clone();
            let vis = self.items[i].visible;
            let n = parts.len();
            total += n;
            let new_items: Vec<Item> = parts
                .into_iter()
                .enumerate()
                .map(|(k, sh)| {
                    let mut it = Item::shape(format!("{base} {}", k + 1), sh);
                    it.visible = vis;
                    it
                })
                .collect();
            self.items.splice(i..i + 1, new_items);
            for x in new_sel.iter_mut() {
                *x += n - 1;
            }
            new_sel.extend(i..i + n);
        }
        self.sel = new_sel;
        self.node_sel = None;
        self.changed();
        self.status = format!("Separado em {total} objetos");
    }

    /// The knife: cut the selected shapes (or, with nothing selected, every
    /// visible shape) that the line from `a` to `b` crosses. The pieces take
    /// the cut object's place in the sewing order and come out selected.
    fn knife_cut(&mut self, a: P, b: P) {
        if a.dist(b) < 0.5 {
            self.status = "Faca: arraste uma linha atravessando o objeto de um lado ao outro".into();
            return;
        }
        let candidates: Vec<usize> = if self.selected_shapes().is_empty() { (0..self.items.len()).filter(|&i| self.items[i].visible).collect() } else { self.selected_shapes() };
        let mut plan: Vec<(usize, Vec<Shape>)> = Vec::new();
        for i in candidates {
            if let Body::Shape(sh) = &self.items[i].body {
                if let Some(parts) = crate::boolean::knife(sh, &[a, b]) {
                    plan.push((i, parts));
                }
            }
        }
        if plan.is_empty() {
            self.status = "Faca: a linha precisa atravessar o objeto de um lado ao outro (comece e termine fora dele)".into();
            return;
        }
        self.checkpoint();
        let cut = plan.len();
        let mut total = 0;
        let mut new_sel = Vec::new();
        plan.sort_by_key(|p| std::cmp::Reverse(p.0));
        for (i, parts) in plan {
            let base = self.items[i].name.clone();
            let group = self.items[i].group;
            let n = parts.len();
            total += n;
            let new_items: Vec<Item> = parts
                .into_iter()
                .enumerate()
                .map(|(k, sh)| {
                    let mut it = Item::shape(format!("{base} {}", (b'a' + (k as u8 % 26)) as char), sh);
                    it.group = group;
                    it
                })
                .collect();
            self.items.splice(i..i + 1, new_items);
            for x in new_sel.iter_mut() {
                *x += n - 1;
            }
            new_sel.extend(i..i + n);
        }
        self.sel = new_sel;
        self.node_sel = None;
        self.guide_sel = None;
        self.changed();
        self.status = if cut == 1 { format!("Cortado em {total} pedaços (Ctrl+Z desfaz)") } else { format!("{cut} objetos cortados em {total} pedaços (Ctrl+Z desfaz)") };
    }

    /// Join the selected shapes into one object (sewn with the first one's settings).
    fn combine(&mut self) {
        let mut shapes = self.selected_shapes();
        if shapes.len() < 2 {
            self.status = "Selecione dois ou mais objetos para juntar".into();
            return;
        }
        shapes.sort_unstable();
        self.checkpoint();
        let first = shapes[0];
        let mut paths = Vec::new();
        let mut guides = Vec::new();
        for &i in &shapes {
            if let Body::Shape(sh) = &self.items[i].body {
                paths.extend(sh.paths.iter().cloned());
                guides.extend(sh.guides.iter().copied());
            }
        }
        if let Body::Shape(sh) = &mut self.items[first].body {
            sh.paths = paths;
            sh.guides = guides;
        }
        self.items[first].touch();
        for &i in shapes[1..].iter().rev() {
            self.items.remove(i);
        }
        self.sel = vec![first];
        self.node_sel = None;
        self.changed();
        self.status = format!("{} objetos combinados (cada parte continua igual; use Unir para fundir)", shapes.len());
    }

    // ------------------------------------------------------------ Organizar

    /// Run a shape operation on the selection with one undo step; on an
    /// error nothing is kept.
    fn shape_op(&mut self, f: impl FnOnce(&mut Vec<Item>, &[usize]) -> Result<(Vec<usize>, String), String>) {
        let sel = self.sel.clone();
        if sel.is_empty() {
            self.status = "Selecione os objetos primeiro".into();
            return;
        }
        let before = self.items.clone();
        match f(&mut self.items, &sel) {
            Ok((new_sel, msg)) => {
                let after = std::mem::replace(&mut self.items, before);
                self.checkpoint();
                self.items = after;
                self.sel = new_sel;
                self.node_sel = None;
                self.nodes_sel.clear();
                self.changed();
                self.status = msg;
            }
            Err(e) => {
                self.items = before;
                self.status = format!("Não deu: {e}");
            }
        }
    }

    fn weld_sel(&mut self) {
        self.shape_op(|items, sel| ops::weld(items, sel).map(|i| (vec![i], "Formas unidas numa só (Ctrl+Z desfaz)".to_string())));
    }

    fn intersect_sel(&mut self) {
        self.shape_op(|items, sel| ops::intersect(items, sel).map(|i| (vec![i], "Ficou só a parte em comum (Ctrl+Z desfaz)".to_string())));
    }

    fn remove_overlap_sel(&mut self) {
        self.shape_op(|items, sel| {
            let (cut, gone) = crate::boolean::cut_items(items, sel, Some(sel), crate::boolean::DEFAULT_OVERLAP);
            if cut.is_empty() && gone.is_empty() {
                return Err("nenhum dos objetos escolhidos fica por baixo de outro".into());
            }
            let mut keep: Vec<usize> = sel.iter().copied().filter(|i| *i < items.len()).collect();
            keep.retain(|i| !gone.contains(i));
            let mut gone = gone;
            gone.sort_unstable();
            for &g in gone.iter().rev() {
                items.remove(g);
                for k in keep.iter_mut() {
                    if *k > g {
                        *k -= 1;
                    }
                }
            }
            Ok((keep, format!("Sobreposição removida de {} objeto(s)", cut.len() + gone.len())))
        });
    }

    fn region_to_line_sel(&mut self) {
        self.shape_op(|items, sel| {
            let n = ops::region_to_line(items, sel);
            if n == 0 {
                return Err("escolha formas fechadas com preenchimento".into());
            }
            Ok((sel.to_vec(), format!("{n} região(ões) virou(aram) contorno")))
        });
    }

    fn set_lock(&mut self, idx: Vec<usize>, on: bool) {
        if idx.is_empty() {
            return;
        }
        self.checkpoint();
        let n = ops::set_locked(&mut self.items, &idx, on);
        if on {
            self.sel.retain(|i| !idx.contains(i));
        }
        self.changed();
        self.status = if on { format!("{n} objeto(s) travado(s): não se movem nem são selecionados até destravar") } else { format!("{n} objeto(s) destravado(s)") };
    }

    fn split_at_point(&mut self) {
        let Some((it, si, ni)) = self.node_sel else {
            self.status = "Escolha um ponto com a ferramenta Editar pontos e depois Dividir".into();
            return;
        };
        let before = self.items.clone();
        match ops::split_at_node(&mut self.items, it, si, ni) {
            Ok(new) => {
                let after = std::mem::replace(&mut self.items, before);
                self.checkpoint();
                self.items = after;
                self.node_sel = None;
                self.sel = match new {
                    Some(n) => vec![it, n],
                    None => vec![it],
                };
                self.changed();
                self.status = if new.is_some() { "Linha dividida em duas".into() } else { "Contorno aberto no ponto escolhido".into() };
            }
            Err(e) => {
                self.items = before;
                self.status = format!("Não deu: {e}");
            }
        }
    }

    /// The transforms the Organizar dialog would apply now (one per copy).
    fn arrange_transforms(&self) -> Vec<Affine> {
        let b = self.sel_bbox();
        if !b.is_valid() {
            return Vec::new();
        }
        let d = &self.arr;
        match d.kind {
            ArrKind::Mirror => vec![crate::arrange::mirror(&b, d.side, d.gap)],
            // the dialog counts copies; the fila counts the original too
            ArrKind::Line => crate::arrange::line(&b, d.count + 1, d.gap, d.angle),
            ArrKind::Grid => crate::arrange::grid(&b, d.rows, d.cols, d.gap, d.gap_y),
            ArrKind::Circle => crate::arrange::around(&b, d.count, d.rx, d.ry, d.turn),
            ArrKind::Floral => crate::arrange::floral(&b, d.petals, d.distance),
            ArrKind::Offset => Vec::new(),
        }
    }

    fn open_arrange(&mut self, kind: ArrKind) {
        if self.sel.is_empty() {
            self.status = "Selecione o objeto a copiar primeiro".into();
            return;
        }
        self.arr.kind = kind;
        self.arr.open = true;
    }

    fn apply_arrange(&mut self) {
        let d = self.arr.clone();
        match d.kind {
            ArrKind::Offset => {
                let dist = if d.outward { d.offset } else { -d.offset };
                self.shape_op(|items, sel| ops::offset_lines(items, sel, dist, d.lines).map(|v| { let n = v.len(); (v, format!("{n} linha(s) paralela(s) criada(s)")) }));
            }
            ArrKind::Floral => {
                self.shape_op(|items, sel| ops::floral(items, sel, d.petals, d.distance, d.weld).map(|v| (v, format!("Padrão floral com {} pétalas", d.petals))));
            }
            _ => {
                let ts = self.arrange_transforms();
                let title = d.kind.title();
                self.shape_op(|items, sel| {
                    if ts.is_empty() {
                        return Err("nenhuma cópia com esses valores".into());
                    }
                    let mut v = ops::add_copies(items, sel, &ts);
                    let n = ts.len();
                    v.extend(sel.iter().copied());
                    v.sort_unstable();
                    Ok((v, format!("{title}: {n} cópia(s) criada(s)")))
                });
            }
        }
        self.arr.open = false;
    }

    /// The Organizar dialog, with a dashed preview drawn on the canvas.
    fn arrange_window(&mut self, ctx: &egui::Context) {
        if !self.arr.open {
            return;
        }
        let mut open = true;
        let mut apply = false;
        let kind = self.arr.kind;
        egui::Window::new(kind.title()).open(&mut open).resizable(false).collapsible(false).default_pos(egui::pos2(380.0, 140.0)).show(ctx, |ui| {
            let d = &mut self.arr;
            egui::Grid::new("arr").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                match kind {
                    ArrKind::Mirror => {
                        ui.label("Lado");
                        egui::ComboBox::from_id_salt("arr_side").selected_text(d.side.label()).show_ui(ui, |ui| {
                            for s in crate::arrange::Side::ALL {
                                ui.selectable_value(&mut d.side, s, s.label());
                            }
                        });
                        ui.end_row();
                        ui.label("Espaço (mm)").on_hover_text("Distância entre o original e a cópia espelhada");
                        ui.add(egui::DragValue::new(&mut d.gap).speed(0.1).range(-200.0..=200.0));
                        ui.end_row();
                    }
                    ArrKind::Line => {
                        ui.label("Cópias").on_hover_text("Quantas cópias além do original");
                        ui.add(egui::DragValue::new(&mut d.count).range(1..=100));
                        ui.end_row();
                        ui.label("Espaço (mm)").on_hover_text("Distância entre uma cópia e a próxima");
                        ui.add(egui::DragValue::new(&mut d.gap).speed(0.1).range(-200.0..=200.0));
                        ui.end_row();
                        ui.label("Ângulo (°)").on_hover_text("Direção da fila: 0 = para a direita, 90 = para baixo. Com Shift ao arrastar, pula de 15 em 15°");
                        let r = ui.add(egui::DragValue::new(&mut d.angle).speed(1.0).range(-360.0..=360.0));
                        if r.dragged() && ui.input(|i| i.modifiers.shift) {
                            d.angle = (d.angle / ANGLE_SNAP).round() * ANGLE_SNAP;
                        }
                        ui.end_row();
                    }
                    ArrKind::Grid => {
                        ui.label("Linhas");
                        ui.add(egui::DragValue::new(&mut d.rows).range(1..=50));
                        ui.end_row();
                        ui.label("Colunas");
                        ui.add(egui::DragValue::new(&mut d.cols).range(1..=50));
                        ui.end_row();
                        ui.label("Espaço lado a lado (mm)");
                        ui.add(egui::DragValue::new(&mut d.gap).speed(0.1).range(-200.0..=200.0));
                        ui.end_row();
                        ui.label("Espaço entre linhas (mm)");
                        ui.add(egui::DragValue::new(&mut d.gap_y).speed(0.1).range(-200.0..=200.0));
                        ui.end_row();
                    }
                    ArrKind::Circle => {
                        ui.label("Quantidade").on_hover_text("Total de peças em volta, contando o original");
                        ui.add(egui::DragValue::new(&mut d.count).range(2..=100));
                        ui.end_row();
                        ui.label("Raio na largura (mm)");
                        ui.add(egui::DragValue::new(&mut d.rx).speed(0.2).range(1.0..=400.0));
                        ui.end_row();
                        ui.label("Raio na altura (mm)").on_hover_text("Igual ao da largura = círculo; diferente = elipse");
                        ui.add(egui::DragValue::new(&mut d.ry).speed(0.2).range(1.0..=400.0));
                        ui.end_row();
                        ui.label("");
                        ui.checkbox(&mut d.turn, "Girar as cópias").on_hover_text("Cada cópia acompanha a curva; desligado, todas ficam de pé como o original");
                        ui.end_row();
                    }
                    ArrKind::Floral => {
                        ui.label("Pétalas").on_hover_text("Total de pétalas, contando a escolhida");
                        ui.add(egui::DragValue::new(&mut d.petals).range(2..=48));
                        ui.end_row();
                        ui.label("Distância do centro (mm)").on_hover_text("0 = as pétalas se encostam no centro; maior = um miolo vazio");
                        ui.add(egui::DragValue::new(&mut d.distance).speed(0.1).range(-100.0..=200.0));
                        ui.end_row();
                        ui.label("");
                        ui.checkbox(&mut d.weld, "Unir tudo numa forma").on_hover_text("As pétalas viram uma única forma, sem costura sobreposta");
                        ui.end_row();
                    }
                    ArrKind::Offset => {
                        ui.label("Linhas");
                        ui.add(egui::DragValue::new(&mut d.lines).range(1..=20));
                        ui.end_row();
                        ui.label("Distância (mm)").on_hover_text("Espaço entre o contorno e a primeira linha, e entre uma linha e outra");
                        ui.add(egui::DragValue::new(&mut d.offset).speed(0.1).range(0.2..=100.0));
                        ui.end_row();
                        ui.label("Lado");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut d.outward, true, "Para fora");
                            ui.radio_value(&mut d.outward, false, "Para dentro");
                        });
                        ui.end_row();
                    }
                }
            });
            ui.add_space(6.0);
            ui.label(RichText::new("A prévia tracejada mostra onde vai ficar.").small().weak());
            ui.horizontal(|ui| {
                if ui.button("Criar").clicked() {
                    apply = true;
                }
                if ui.button("Cancelar").clicked() {
                    d.open = false;
                }
            });
        });
        if !open {
            self.arr.open = false;
        }
        if apply {
            self.apply_arrange();
        }
    }

    /// Outlines of where the Organizar dialog would put things.
    fn arrange_preview(&self) -> Vec<Vec<P>> {
        if !self.arr.open {
            return Vec::new();
        }
        let outlines: Vec<Vec<P>> = self.sel.iter().filter_map(|&i| self.items.get(i)).flat_map(item_outlines).collect();
        if self.arr.kind == ArrKind::Offset {
            let d = if self.arr.outward { self.arr.offset } else { -self.arr.offset };
            let mut out = Vec::new();
            for &i in &self.sel {
                if let Some(Body::Shape(s)) = self.items.get(i).map(|x| &x.body) {
                    if s.is_closed() {
                        for paths in crate::boolean::offset_lines(s, d, self.arr.lines) {
                            out.extend(paths.iter().map(|sp| { let mut v = sp.flatten(); if sp.closed { if let Some(f) = v.first().copied() { v.push(f); } } v }));
                        }
                    }
                }
            }
            return out;
        }
        let mut out = Vec::new();
        for t in self.arrange_transforms() {
            for o in &outlines {
                out.push(o.iter().map(|q| t.apply(*q)).collect());
            }
        }
        out
    }
}

pub fn sample_design() -> Vec<Item> {
    let heart = SubPath {
        nodes: vec![
            Node { p: p(0.0, -8.0), cin: p(-3.0, -14.0), cout: p(3.0, -14.0) },
            Node { p: p(14.0, -20.0), cin: p(8.0, -20.0), cout: p(21.0, -20.0) },
            Node { p: p(26.0, -6.0), cin: p(26.0, -15.0), cout: p(26.0, 4.0) },
            Node { p: p(0.0, 26.0), cin: p(14.0, 14.0), cout: p(-14.0, 14.0) },
            Node { p: p(-26.0, -6.0), cin: p(-26.0, 4.0), cout: p(-26.0, -15.0) },
            Node { p: p(-14.0, -20.0), cin: p(-21.0, -20.0), cout: p(-8.0, -20.0) },
        ],
        closed: true,
    };
    let heart_sew = Sewing { fill: FillKind::Tatami, fill_color: 5, line: LineKind::None, fill_angle: 45.0, ..Sewing::default() };
    let ring_sew = Sewing { fill: FillKind::None, line: LineKind::Satin, line_color: 2, satin_width: 3.5, ..Sewing::default() };
    let mut star = Vec::new();
    for k in 0..10 {
        let r = if k % 2 == 0 { 9.0 } else { 4.0 };
        let a = std::f64::consts::PI * (k as f64) / 5.0 - std::f64::consts::FRAC_PI_2;
        star.push(Node::corner(p(r * a.cos(), r * a.sin() - 60.0)));
    }
    let star_sew = Sewing { fill: FillKind::Satin, fill_color: 11, line: LineKind::Running, line_color: 6, fill_angle: 0.0, dir_mode: DirMode::Auto, ..Sewing::default() };
    vec![
        Item::shape("Coração", Shape::new(vec![heart], heart_sew)),
        Item::shape("Anel", Shape::new(vec![ellipse_path(p(0.0, 2.0), 42.0, 42.0)], ring_sew)),
        Item::shape("Estrela", Shape::new(vec![SubPath { nodes: star, closed: true }], star_sew)),
    ]
}

// ------------------------------------------------------------------ UI helpers

/// Add the computer's own symbol fonts as fallbacks so the toolbar icons show.
fn install_symbol_fonts(ctx: &egui::Context) {
    let candidates = [
        "/usr/share/fonts/google-noto/NotoSansSymbols2-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
        "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf",
        "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/google-noto-vf/NotoSansSymbols[wght].ttf",
    ];
    let mut defs = egui::FontDefinitions::default();
    let mut added = false;
    for (i, path) in candidates.iter().enumerate() {
        if let Ok(data) = std::fs::read(path) {
            let name = format!("sys-symbols-{i}");
            defs.font_data.insert(name.clone(), Arc::new(egui::FontData::from_owned(data)));
            for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                defs.families.entry(fam).or_default().push(name.clone());
            }
            added = true;
        }
    }
    if added {
        ctx.set_fonts(defs);
    }
}

fn group(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::group(ui.style()).inner_margin(egui::Margin::symmetric(6, 3)).show(ui, |ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        ui.vertical(|ui| {
            ui.horizontal_top(|ui| add(ui));
            let c = ui.visuals().weak_text_color();
            ui.label(RichText::new(title).small().color(c));
        });
    });
}

fn big(ui: &mut egui::Ui, icon: &str, label: &str, on: bool) -> egui::Response {
    let mut txt = RichText::new(format!("{icon}\n{label}")).size(12.0);
    if on {
        txt = txt.color(Color32::BLACK);
    }
    let mut b = egui::Button::new(txt).min_size(egui::vec2(58.0, 50.0));
    if on {
        b = b.fill(Color32::from_rgb(255, 200, 110));
    }
    ui.add(b)
}

fn small(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).size(12.5)).frame(false))
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.agent_step();
        if std::mem::take(&mut self.shot_circle) && !self.items.is_empty() {
            self.sel = vec![self.items.len() - 1];
            self.arr.kind = ArrKind::Circle;
            self.arr.count = 8;
            self.arr.rx = 22.0;
            self.arr.ry = 22.0;
            self.arr.open = true;
        }
        if std::mem::take(&mut self.shot_select) && !self.items.is_empty() {
            self.sel = vec![0];
        }
        self.rebuild();
        // locked objects are never selected; picked points must still exist
        {
            let items = &self.items;
            self.sel = unlocked(items, &self.sel);
            self.nodes_sel.retain(|&(it, si, ni)| matches!(items.get(it).map(|x| &x.body), Some(Body::Shape(s)) if s.paths.get(si).is_some_and(|sp| ni < sp.nodes.len())));
        }
        if self.tool != Tool::Nodes {
            self.nodes_sel.clear();
        }

        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        for p in dropped {
            self.open_path(p);
        }

        self.shortcuts(&ctx);
        self.ribbon(ui);
        self.status_bar(ui);
        self.simulator(ui);
        self.draw_docked_panels(ui);
        let bg = self.theme().page_bg;
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(bg)).show(ui, |ui| self.canvas(ui));
        self.draw_floating_and_overlays(&ctx);

        self.dialogs(&ctx);
        self.charts_window(&ctx);
        self.swap_chart_window(&ctx);
        self.batch_window(&ctx);
        self.arrange_window(&ctx);
        self.settings_window(&ctx);
        self.calib_window(&ctx);
        self.overview_window(&ctx);
        self.ai_window(&ctx);
        self.welcome_window(&ctx);
        self.recovery_window(&ctx);
        self.ai_poll();
        self.scan_poll(&ctx);
        self.autosave_step(&ctx);
        self.rebuild();

        if self.sim_playing {
            let dt = ctx.input(|i| i.stable_dt).min(0.1) as f64;
            let n = self.stream.len() as f64;
            if self.sim_pos >= n {
                self.sim_pos = 0.0;
            }
            self.sim_pos += self.sim_speed as f64 * dt;
            if self.sim_pos >= n {
                self.sim_pos = f64::MAX;
                self.sim_playing = false;
            }
            ctx.request_repaint();
        }

        self.screenshot_step(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.remove_recovery();
    }
}

impl App {
    // ------------------------------------------------------------ AI prompt panel

    fn open_assistant(&mut self) {
        self.ai.open = true;
        self.ai.check_programs();
    }

    fn ai_send(&mut self) {
        use crate::assistant as asst;
        if self.ai.job.is_some() {
            return;
        }
        let kind = self.ai.kind;
        if !kind.runs_here() {
            self.ai.say(format!("· {}", kind.help()));
            return;
        }
        let prompt = self.ai.prompt.trim().to_string();
        if prompt.is_empty() {
            self.status = "Escreva o pedido para o agente".into();
            return;
        }
        if self.ai.template().trim().is_empty() {
            self.ai.say("✗ Este agente não tem linha de comando. Escreva uma em Arquivo → Configurações.");
            return;
        }
        if self.agent.is_none() {
            // the live link lets the agent draw in this window (this run only)
            self.start_agent();
            if self.agent.is_some() {
                self.ai.say("· conexão ao vivo com a janela ligada");
            }
        }
        let me = asst::self_path();
        let cfg = match asst::write_mcp_config(&me) {
            Ok(f) => f.to_string_lossy().into_owned(),
            Err(e) => {
                self.ai.say(format!("✗ não foi possível gravar a configuração do MCP: {e}"));
                return;
            }
        };
        // a follow-up continues the same conversation, so the agent remembers
        // what it did and what was said
        let session = self.ai.current_session();
        let words = match &session {
            Some(id) => asst::fill(&self.ai.continues[AiPanel::idx(kind)], &prompt, &me, &cfg, id),
            None => {
                let text = if self.ai.context { asst::with_context(&prompt) } else { prompt.clone() };
                asst::fill(self.ai.template(), &text, &me, &cfg, "")
            }
        };
        if session.is_none() {
            *self.ai.session.lock().unwrap() = None;
            self.ai.session_kind = Some(kind);
        }
        let home = std::env::var_os("HOME").map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(|| PathBuf::from("/"));
        self.ai.say(String::new());
        self.ai.say(format!("› {prompt}"));
        self.ai.say(if session.is_some() { format!("· continuando a conversa com {}…", kind.label()) } else { format!("· iniciando {} (conversa nova)…", kind.label()) });
        self.ai.prompt.clear();
        let ctx = self.ctx.clone();
        match asst::Job::start(&words, &home, self.ai.lines.clone(), self.ai.session.clone(), move || ctx.request_repaint()) {
            Ok(j) => {
                self.ai.job = Some(j);
                self.status = format!("{} está trabalhando no desenho…", kind.label());
            }
            Err(e) => self.ai.say(format!("✗ {e}")),
        }
    }

    fn ai_stop(&mut self) {
        if let Some(mut j) = self.ai.job.take() {
            j.stop();
            self.ai.say("■ parado");
            self.status = "Agente parado".into();
        }
    }

    /// Notice when the agent's program has finished.
    fn ai_poll(&mut self) {
        let Some(job) = &mut self.ai.job else { return };
        match job.finished() {
            Some(code) => {
                let secs = job.started.elapsed().as_secs();
                self.ai.job = None;
                // let the reader threads hand over the last lines
                std::thread::sleep(std::time::Duration::from_millis(30));
                let how = match code {
                    Some(0) => "terminou".to_string(),
                    Some(c) => format!("terminou com o código {c}"),
                    None => "foi encerrado".to_string(),
                };
                self.ai.say(format!("· o agente {how} ({secs} s)"));
                self.status = format!("Agente de IA {how}");
            }
            None => self.ctx.request_repaint_after(std::time::Duration::from_millis(500)),
        }
    }

    fn ai_window(&mut self, ctx: &egui::Context) {
        use crate::assistant::KINDS;
        if !self.ai.open {
            return;
        }
        let mut open = true;
        let mut send = false;
        let mut stop = false;
        let mut to_settings = false;
        egui::Window::new("Assistente de IA").open(&mut open).default_size([560.0, 460.0]).resizable(true).collapsible(true).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Agente:");
                let found = self.ai.found;
                let mut kind = self.ai.kind;
                egui::ComboBox::from_id_salt("ai_kind").selected_text(kind.label()).width(200.0).show_ui(ui, |ui| {
                    for (i, k) in KINDS.into_iter().enumerate() {
                        let mark = if !k.runs_here() { "  (só pelo MCP)" } else if found[i] { "  ✔" } else { "  (não encontrado)" };
                        ui.selectable_value(&mut kind, k, format!("{}{mark}", k.label()));
                    }
                });
                if kind != self.ai.kind {
                    self.ai.kind = kind;
                    self.ai.save();
                }
                if ui.button("⚙ Comandos…").on_hover_text("Arquivo → Configurações").clicked() {
                    to_settings = true;
                }
            });
            let k = self.ai.kind;
            let i = AiPanel::idx(k);
            if !k.runs_here() {
                ui.label(RichText::new(k.help()).italics());
            } else if !self.ai.found[i] {
                ui.colored_label(Color32::from_rgb(220, 140, 40), format!("Programa não encontrado. {} Instale-o ou ajuste a linha de comando em Configurações.", k.help()));
            } else {
                ui.label(RichText::new(k.help()).small().weak());
            }
            ui.add_space(2.0);
            if self.ai.current_session().is_some() {
                ui.label(RichText::new("💬 Conversa em andamento: o próximo pedido continua de onde parou (para corrigir ou refinar).").small().color(Color32::from_rgb(60, 160, 220)));
            } else {
                ui.label(RichText::new("Depois do primeiro pedido, os seguintes continuam a mesma conversa.").small().weak());
            }
            ui.add_space(2.0);
            let running = self.ai.job.is_some();
            let edit = egui::TextEdit::multiline(&mut self.ai.prompt)
                .hint_text("Ex.: crie uma flor colorida de 8 cm com pétalas em cetim e exporte em ~/Bordados/flor.pes")
                .desired_rows(3)
                .desired_width(f32::INFINITY);
            let r = ui.add_enabled(!running, edit);
            if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.command) {
                send = true;
            }
            ui.horizontal(|ui| {
                if running {
                    if ui.button("■ Parar").clicked() {
                        stop = true;
                    }
                    ui.spinner();
                    let secs = self.ai.job.as_ref().map(|j| j.started.elapsed().as_secs()).unwrap_or(0);
                    ui.label(format!("trabalhando… {secs} s"));
                } else {
                    let can = k.runs_here() && !self.ai.prompt.trim().is_empty();
                    if ui.add_enabled(can, egui::Button::new("▶ Enviar")).on_hover_text("Ctrl+Enter").clicked() {
                        send = true;
                    }
                    if ui.button("Limpar").clicked() {
                        self.ai.lines.lock().unwrap().clear();
                    }
                    let has = self.ai.current_session().is_some();
                    if ui
                        .add_enabled(has, egui::Button::new("✚ Nova conversa"))
                        .on_hover_text("O próximo pedido começa do zero, sem lembrar do que foi dito antes")
                        .clicked()
                    {
                        self.ai.new_conversation();
                        self.ai.say("· conversa nova: o próximo pedido começa do zero");
                    }
                }
                ui.checkbox(&mut self.ai.context, "Explicar o OpenStitch ao agente").on_hover_text("Coloca antes do pedido uma frase dizendo que ele controla este editor pelas ferramentas do OpenStitch");
            });
            ui.separator();
            let lines = self.ai.lines.lock().unwrap().clone();
            egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                if lines.is_empty() {
                    ui.label(RichText::new("O que o agente disser e fizer aparece aqui. Cada mudança no desenho entra no desfazer (Ctrl+Z).").weak());
                }
                for l in &lines {
                    let t = RichText::new(l).monospace();
                    let t = if l.starts_with('✗') || l.starts_with("  ✗") {
                        t.color(Color32::from_rgb(220, 80, 70))
                    } else if l.starts_with('▸') || l.starts_with('·') {
                        t.weak()
                    } else if l.starts_with('›') {
                        t.strong()
                    } else {
                        t
                    };
                    ui.add(egui::Label::new(t).wrap());
                }
            });
        });
        if send {
            self.ai_send();
        }
        if stop {
            self.ai_stop();
        }
        if to_settings {
            self.settings_open = true;
        }
        if !open {
            self.ai.open = false;
        }
    }

    // ------------------------------------------------------------ general settings

    /// Calibration: a bar of a known length drawn at 100% zoom; the person
    /// measures it with a real ruler and types what they got.
    fn calib_window(&mut self, ctx: &egui::Context) {
        if !self.calib_open {
            return;
        }
        let mut open = true;
        let u = self.units;
        let bar = calib_bar_mm(u);
        let base = self.base_zoom();
        let ink = self.theme().ink;
        let mut apply: Option<f64> = None;
        let at = self.canvas_rect.map_or(egui::pos2(380.0, 160.0), |r| r.min + egui::vec2(RULER_PX + 30.0, RULER_PX + 30.0));
        egui::Window::new("Calibrar o tamanho real").open(&mut open).collapsible(false).resizable(false).default_pos(at).show(ctx, |ui| {
            ui.label("Encoste uma régua de verdade na tela e meça a barra abaixo, de uma ponta à outra.");
            ui.add_space(6.0);
            let len = bar as f32 * base;
            let (r, _) = ui.allocate_exact_size(egui::vec2(len + 24.0, 40.0), Sense::hover());
            let x0 = r.min.x + 12.0;
            let painter = ui.painter_at(r);
            painter.rect_filled(Rect::from_min_size(Pos2::new(x0, r.min.y + 4.0), egui::vec2(len, 12.0)), 0.0, Color32::from_rgb(0, 170, 220));
            // ticks every centimetre, or every quarter inch
            let (tick, every) = if u == Units::Inch { (measure::MM_PER_INCH / 4.0, 4) } else { (10.0, 1) };
            let n = (bar / tick).round() as usize;
            for k in 0..=n {
                let x = x0 + (k as f64 * tick) as f32 * base;
                let major = k % every == 0;
                painter.line_segment([Pos2::new(x, r.min.y + 4.0), Pos2::new(x, r.min.y + if major { 24.0 } else { 20.0 })], Stroke::new(1.0, ink));
                if major {
                    painter.text(Pos2::new(x, r.min.y + 26.0), Align2::CENTER_TOP, format!("{}", k / every), FontId::proportional(10.0), ink);
                }
            }
            ui.label(format!("A barra deveria medir {} ({}).", u.fmt(bar), if u == Units::Inch { "marcas a cada 1/4 de polegada" } else { "marcas a cada centímetro" }));
            ui.horizontal(|ui| {
                ui.label("Na sua régua ela mede:");
                ui.add(len_drag(&mut self.calib_measured, u).range(10.0..=1000.0).speed(0.2));
            });
            ui.label(RichText::new("Depois de calibrar, o zoom 1:1 (Exibir → Zoom) mostra o bordado do tamanho que ele sai no tecido.").small());
            ui.horizontal(|ui| {
                if ui.button("✔ Aplicar").clicked() {
                    apply = Some((self.screen_scale * bar / self.calib_measured.max(1.0)).clamp(0.3, 3.0));
                }
                if ui.button("Voltar ao padrão").on_hover_text("96 pontos por polegada, o padrão das telas de computador").clicked() {
                    apply = Some(1.0);
                }
            });
        });
        if let Some(scale) = apply {
            let at_real = (self.zoom - self.base_zoom()).abs() < 1e-3;
            self.screen_scale = scale;
            save_setting("escala_tela", scale);
            if at_real {
                self.zoom = self.base_zoom();
            }
            self.calib_measured = bar;
            self.status = format!("Tela calibrada: 1:1 agora mostra {:.2} pontos por mm", self.base_zoom());
            open = false;
        }
        self.calib_open = open;
    }

    /// The reference window: the whole design small, with the part the canvas
    /// shows; clicking or dragging there moves the view.
    fn overview_window(&mut self, ctx: &egui::Context) {
        if !self.overview {
            return;
        }
        let Some(crect) = self.canvas_rect else { return };
        let (hw, hh) = (self.hoop.w / 2.0, self.hoop.h / 2.0);
        let mut wb = BBox { min: p(-hw, -hh), max: p(hw, hh) };
        let st = stitch::stats(&self.runs);
        if st.bbox.is_valid() {
            wb.union(&st.bbox);
        }
        let pad = wb.w().max(wb.h()) * 0.04;
        wb.min = wb.min - p(pad, pad);
        wb.max = wb.max + p(pad, pad);
        let aspect = (wb.h() / wb.w().max(1e-6)) as f32;
        let size = if aspect > 1.0 { egui::vec2(OVERVIEW_PX / aspect, OVERVIEW_PX) } else { egui::vec2(OVERVIEW_PX, OVERVIEW_PX * aspect) };
        let th = self.theme();
        let mut open = true;
        let mut go: Option<P> = None;
        egui::Window::new("Janela de referência")
            .open(&mut open)
            .resizable(false)
            .collapsible(true)
            .default_pos(Pos2::new(crect.max.x - size.x - 40.0, crect.min.y + RULER_PX + 12.0))
            .show(ctx, |ui| {
                let (r, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
                let k = size.x / wb.w() as f32;
                let to = |q: P| Pos2::new(r.min.x + (q.x - wb.min.x) as f32 * k, r.min.y + (q.y - wb.min.y) as f32 * k);
                let painter = ui.painter_at(r);
                painter.rect_filled(r, 0.0, th.page_bg);
                painter.rect_filled(Rect::from_two_pos(to(p(-hw, -hh)), to(p(hw, hh))), 0.0, th.fabric);
                // the stitches, thinned out on big designs
                let stride = (self.stream.len() / 4000).max(1);
                let mut color = self.runs.first().map(|r| r.color).unwrap_or(20);
                let mut line: Vec<Pos2> = Vec::new();
                let flush = |line: &mut Vec<Pos2>, c: u8| {
                    if line.len() >= 2 {
                        painter.add(egui::Shape::line(std::mem::take(line), Stroke::new(1.0, c32(c))));
                    }
                    line.clear();
                };
                for (n, c) in self.stream.iter().enumerate() {
                    match c {
                        Cmd::Stitch(q) => {
                            if n % stride == 0 || line.is_empty() {
                                line.push(to(*q));
                            }
                        }
                        Cmd::Jump(..) => flush(&mut line, color),
                        Cmd::ColorChange(c) => {
                            flush(&mut line, color);
                            color = *c;
                        }
                        Cmd::End => {}
                    }
                }
                flush(&mut line, color);
                let vis = Rect::from_two_pos(to(self.s2w(crect, crect.min)), to(self.s2w(crect, crect.max))).intersect(r);
                painter.rect_filled(vis, 0.0, Color32::from_rgba_unmultiplied(220, 40, 40, 12));
                painter.rect_stroke(vis, 0.0, Stroke::new(1.5, Color32::from_rgb(220, 40, 40)), StrokeKind::Inside);
                if resp.clicked() || resp.dragged() {
                    if let Some(pp) = resp.interact_pointer_pos() {
                        go = Some(p(wb.min.x + ((pp.x - r.min.x) / k) as f64, wb.min.y + ((pp.y - r.min.y) / k) as f64));
                    }
                }
                resp.on_hover_text("Clique ou arraste para mostrar essa parte do desenho");
            });
        if let Some(q) = go {
            // put that point in the middle of the canvas
            self.pan = -egui::vec2(q.x as f32, q.y as f32) * self.zoom;
        }
        self.overview = open;
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        use crate::assistant::KINDS;
        if !self.settings_open {
            return;
        }
        let mut open = true;
        let mut dark = self.dark;
        let mut allow = self.agent.is_some();
        let u = self.units;
        egui::Window::new("Configurações").open(&mut open).default_size([620.0, 520.0]).resizable(true).collapsible(false).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                ui.heading("Aparência");
                ui.checkbox(&mut dark, "Tema escuro (também escurece o tecido)");
                ui.add_space(8.0);

                ui.heading("Novo desenho");
                ui.horizontal(|ui| {
                    ui.label("Tipo de máquina:");
                    let m = maquina(&self.maquina);
                    egui::ComboBox::from_id_salt("maquina")
                        .selected_text(m.nome)
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            for opt in &MAQUINAS {
                                if ui.selectable_label(m.id == opt.id, opt.nome).on_hover_text(opt.dica).clicked() {
                                    self.maquina = opt.id.to_string();
                                    save_setting("maquina", opt.id);
                                }
                            }
                        })
                        .response
                        .on_hover_text(m.dica);
                });
                ui.label(RichText::new(maquina(&self.maquina).dica).small().weak());
                ui.horizontal(|ui| {
                    ui.label("Bastidor padrão:");
                    let cur = HOOPS.iter().find(|h| h.1 == self.default_hoop.w && h.2 == self.default_hoop.h).map(|h| h.0.to_string()).unwrap_or_else(|| format!("{} × {} mm", self.default_hoop.w, self.default_hoop.h));
                    let hoops = hoops_for(&self.maquina);
                    egui::ComboBox::from_id_salt("default_hoop").selected_text(cur).width(150.0).show_ui(ui, |ui| {
                        for h in hoops {
                            if ui.selectable_label(self.default_hoop.w == h.1 && self.default_hoop.h == h.2, h.0).clicked() {
                                self.default_hoop = Hoop { w: h.1, h: h.2 };
                                save_setting("bastidor_padrao", serde_json::json!([h.1, h.2]));
                            }
                        }
                    });
                });
                if !hoop_fits(maquina(&self.maquina), self.default_hoop.w, self.default_hoop.h) {
                    ui.label(RichText::new("Este bastidor é maior que a máquina escolhida.").small().color(Color32::from_rgb(220, 140, 40)));
                }
                ui.label(RichText::new("Vale para Arquivo → Novo e para quando o programa abrir.").small().weak());
                if ui.checkbox(&mut self.show_welcome, "Mostrar a tela de início ao abrir").changed() {
                    save_setting("inicio", self.show_welcome);
                }
                ui.add_space(8.0);

                ui.heading("Cópia de segurança");
                let mut auto_on = self.autosave_mins > 0;
                let mut auto_mins = if auto_on { self.autosave_mins } else { self.autosave_last_mins };
                let mut auto_changed = false;
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut auto_on, "Guardar uma cópia de recuperação").changed() {
                        auto_changed = true;
                    }
                    ui.add_enabled_ui(auto_on, |ui| {
                        ui.label("a cada");
                        if ui.add(egui::DragValue::new(&mut auto_mins).range(autosave::EVERY_RANGE.0..=autosave::EVERY_RANGE.1)).changed() {
                            auto_changed = true;
                        }
                        ui.label(if auto_mins == 1 { "minuto" } else { "minutos" });
                    });
                });
                if auto_changed {
                    auto_mins = auto_mins.clamp(autosave::EVERY_RANGE.0, autosave::EVERY_RANGE.1);
                    self.autosave_last_mins = auto_mins;
                    self.autosave_mins = if auto_on { auto_mins } else { 0 };
                    self.autosave_err_shown = false;
                    save_setting("copia_minutos", self.autosave_mins);
                    if auto_on {
                        self.autosave_at = Instant::now();
                    } else {
                        self.remove_recovery();
                    }
                }
                ui.label(RichText::new("Se o programa fechar de repente, o desenho volta na próxima vez. O seu arquivo não é mexido.").small().weak());
                ui.add_space(8.0);

                ui.heading("Cortes de linha");
                let mut trims = self.trims;
                ui.horizontal(|ui| {
                    ui.label("Cortar a linha:");
                    egui::ComboBox::from_id_salt("trim_when").selected_text(trims.quando.label()).width(220.0).show_ui(ui, |ui| {
                        for w in TrimWhen::ALL.iter().copied() {
                            ui.selectable_value(&mut trims.quando, w, w.label());
                        }
                    });
                });
                ui.add_enabled_ui(trims.quando != TrimWhen::Never, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Salto mínimo para cortar");
                        ui.add(len_drag(&mut trims.minimo_mm, u).range(TRIM_MIN_RANGE.0..=TRIM_MIN_RANGE.1).speed(0.1));
                    });
                });
                ui.label(RichText::new("Vale para este desenho e para os próximos. Nos saltos sem corte a linha fica solta por cima do tecido, para cortar à mão. O arquivo da máquina leva esta escolha.").small().weak());
                trims = trims.clamped();
                if trims != self.trims {
                    self.trims = trims;
                    self.default_trims = trims;
                    if let Ok(v) = serde_json::to_value(trims) {
                        save_setting("cortes_de_linha", v);
                    }
                    self.changed();
                }
                ui.add_space(8.0);

                ui.heading("Arquivos DST");
                let mut dst = self.dst;
                ui.checkbox(&mut dst.marcar_cortes, "Marcar os cortes com saltos seguidos");
                ui.horizontal(|ui| {
                    ui.label("Saltos seguidos que valem um corte");
                    ui.add(egui::DragValue::new(&mut dst.saltos_corte).range(formats::CUT_JUMPS_RANGE.0..=formats::CUT_JUMPS_RANGE.1));
                });
                ui.label(
                    RichText::new("O DST não tem um código de corte: a máquina corta quando encontra vários saltos seguidos. Use o número pedido pela sua máquina (3 na maioria).")
                        .small()
                        .weak(),
                );
                dst = dst.clamped();
                if dst != self.dst {
                    self.dst = dst;
                    if let Ok(v) = serde_json::to_value(dst) {
                        save_setting("dst", v);
                    }
                }
                ui.add_space(8.0);

                let open_bar = std::mem::take(&mut self.open_bar_sec);
                egui::CollapsingHeader::new(RichText::new("Barra de acesso rápido").strong())
                    .default_open(false)
                    .open(open_bar.then_some(true))
                    .show(ui, |ui| {
                        let mut bar_changed = false;
                        let mut swap_left: Option<usize> = None;
                        let mut swap_right: Option<usize> = None;
                        let mut remove_at: Option<usize> = None;
                        let len = self.quick_bar.len();
                        if len == 0 {
                            ui.label(RichText::new("Nenhum botão na barra.").small().weak());
                        }
                        for (i, &a) in self.quick_bar.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(format!("{} {}", a.icon(), a.label()));
                                if ui.add_enabled(i > 0, egui::Button::new("◀").small()).on_hover_text("Mover para a esquerda").clicked() {
                                    swap_left = Some(i);
                                }
                                if ui.add_enabled(i + 1 < len, egui::Button::new("▶").small()).on_hover_text("Mover para a direita").clicked() {
                                    swap_right = Some(i);
                                }
                                if ui.small_button("✕").on_hover_text("Tirar da barra").clicked() {
                                    remove_at = Some(i);
                                }
                            });
                        }
                        if let Some(i) = swap_left {
                            self.quick_bar.swap(i, i - 1);
                            bar_changed = true;
                        }
                        if let Some(i) = swap_right {
                            self.quick_bar.swap(i, i + 1);
                            bar_changed = true;
                        }
                        if let Some(i) = remove_at {
                            self.quick_bar.remove(i);
                            bar_changed = true;
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            let can_add = self.quick_bar.len() < MAX_QUICK_BAR;
                            let mut to_add: Option<Action> = None;
                            ui.add_enabled_ui(can_add, |ui| {
                                egui::ComboBox::from_id_salt("quick_bar_add")
                                    .selected_text("Adicionar…")
                                    .width(220.0)
                                    .show_ui(ui, |ui| {
                                        for a in Action::ALL.iter().copied() {
                                            if !self.quick_bar.contains(&a) && ui.selectable_label(false, format!("{} {}", a.icon(), a.label())).clicked() {
                                                to_add = Some(a);
                                            }
                                        }
                                    });
                            });
                            if let Some(a) = to_add {
                                if self.quick_bar.len() < MAX_QUICK_BAR && !self.quick_bar.contains(&a) {
                                    self.quick_bar.push(a);
                                    bar_changed = true;
                                }
                            }
                            if ui.button("Restaurar padrão").clicked() {
                                self.quick_bar = keys::default_bar();
                                self.quick_bar.truncate(MAX_QUICK_BAR);
                                bar_changed = true;
                            }
                        });
                        if self.quick_bar.len() >= MAX_QUICK_BAR {
                            ui.label(RichText::new(format!("Limite de {MAX_QUICK_BAR} botões na barra.")).small().weak());
                        }
                        if bar_changed {
                            save_setting("barra_rapida", keys::bar_to_json(&self.quick_bar));
                        }
                    });
                ui.add_space(6.0);

                let open_keys = std::mem::take(&mut self.open_keys_sec);
                egui::CollapsingHeader::new(RichText::new("Atalhos de teclado").strong())
                    .default_open(false)
                    .open(open_keys.then_some(true))
                    .show(ui, |ui| {
                        if !self.key_msg.is_empty() {
                            let col = if self.key_msg_err { Color32::from_rgb(220, 90, 70) } else { ui.visuals().weak_text_color() };
                            ui.label(RichText::new(&self.key_msg).small().color(col));
                        }
                        egui::Grid::new("keymap_grid").num_columns(3).spacing([10.0, 4.0]).show(ui, |ui| {
                            for act in Action::ALL.iter().copied() {
                                ui.label(act.label());
                                if act.fixed() {
                                    let txt = self.keymap.get(act).map(|c| c.text().to_string()).unwrap_or_else(|| "—".into());
                                    ui.label(RichText::new(format!("{txt} (fixo)")).weak());
                                    ui.label("");
                                } else {
                                    let waiting = self.key_wait == Some(act);
                                    let label = if waiting {
                                        "Pressione as teclas…".to_string()
                                    } else {
                                        self.keymap.get(act).map(|c| c.text().to_string()).unwrap_or_else(|| "—".into())
                                    };
                                    let mut txt = RichText::new(label);
                                    if waiting {
                                        txt = txt.color(Color32::BLACK);
                                    }
                                    let mut btn = egui::Button::new(txt).min_size(egui::vec2(140.0, 0.0));
                                    if waiting {
                                        btn = btn.fill(Color32::from_rgb(255, 200, 110));
                                    }
                                    let resp = ui.add(btn).on_hover_text(if waiting { "Esc cancela" } else { "Clique e pressione o novo atalho" });
                                    if resp.clicked() {
                                        self.key_wait = if waiting { None } else { Some(act) };
                                        self.key_msg.clear();
                                        self.key_msg_err = false;
                                    }
                                    if ui
                                        .add_enabled(self.keymap.get(act).is_some(), egui::Button::new("✕").small())
                                        .on_hover_text("Remover atalho")
                                        .clicked()
                                    {
                                        if self.key_wait == Some(act) {
                                            self.key_wait = None;
                                        }
                                        match self.keymap.set(act, None) {
                                            Ok(_) => {
                                                self.key_msg.clear();
                                                self.key_msg_err = false;
                                                save_setting("atalhos", self.keymap.to_json());
                                            }
                                            Err(e) => {
                                                self.key_msg = e;
                                                self.key_msg_err = true;
                                            }
                                        }
                                    }
                                }
                                ui.end_row();
                            }
                        });
                        ui.add_space(4.0);
                        if ui.button("Restaurar padrão").clicked() {
                            self.keymap.reset();
                            self.key_wait = None;
                            self.key_msg.clear();
                            self.key_msg_err = false;
                            save_setting("atalhos", self.keymap.to_json());
                        }
                    });
                ui.add_space(8.0);

                ui.heading("Agente de IA");
                ui.checkbox(&mut allow, "Permitir agente de IA (conexão ao vivo com esta janela)");
                ui.horizontal(|ui| {
                    ui.label("Agente do assistente:");
                    let mut kind = self.ai.kind;
                    egui::ComboBox::from_id_salt("settings_ai_kind").selected_text(kind.label()).width(200.0).show_ui(ui, |ui| {
                        for k in KINDS {
                            ui.selectable_value(&mut kind, k, k.label());
                        }
                    });
                    if kind != self.ai.kind {
                        self.ai.kind = kind;
                        self.ai.save();
                    }
                });
                if ui.checkbox(&mut self.ai.context, "Explicar o OpenStitch ao agente antes do pedido").changed() {
                    self.ai.save();
                }
                ui.add_space(4.0);
                ui.label("Linha de comando de cada agente. Use {prompt} para o pedido, {openstitch} para este programa e {mcp_config} para o arquivo de configuração do MCP e {sessao} para a conversa em andamento. O programa é iniciado direto, sem terminal. Por segurança, o agente só pode usar as ferramentas do OpenStitch: não há ninguém para aprovar outros comandos.");
                let mut changed = false;
                for (i, k) in KINDS.into_iter().enumerate() {
                    ui.add_space(4.0);
                    if !k.runs_here() {
                        ui.label(RichText::new(k.label()).strong());
                        ui.label(RichText::new(k.help()).small());
                        continue;
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(k.label()).strong());
                        let mark = if self.ai.found[i] { RichText::new("✔ encontrado").color(Color32::from_rgb(40, 170, 70)) } else { RichText::new("não encontrado").color(Color32::from_rgb(200, 130, 40)) };
                        ui.label(mark.small());
                        if !k.default_template().is_empty() && self.ai.templates[i] != k.default_template() && ui.small_button("Restaurar padrão").clicked() {
                            self.ai.templates[i] = k.default_template().to_string();
                            changed = true;
                        }
                    });
                    let r = ui.add(egui::TextEdit::multiline(&mut self.ai.templates[i]).font(egui::TextStyle::Monospace).desired_rows(2).desired_width(f32::INFINITY));
                    if r.changed() {
                        changed = true;
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Continuar a conversa ({sessao}; vazio = cada pedido começa do zero):").small());
                        if !k.default_continue().is_empty() && self.ai.continues[i] != k.default_continue() && ui.small_button("Restaurar padrão").clicked() {
                            self.ai.continues[i] = k.default_continue().to_string();
                            changed = true;
                        }
                    });
                    let r = ui.add(egui::TextEdit::multiline(&mut self.ai.continues[i]).font(egui::TextStyle::Monospace).desired_rows(2).desired_width(f32::INFINITY));
                    if r.changed() {
                        changed = true;
                    }
                }
                if changed {
                    self.ai.save();
                    self.ai.check_programs();
                }
                ui.add_space(8.0);
                if let Some(f) = settings_file() {
                    ui.label(RichText::new(format!("Guardado em {}", f.display())).small().weak());
                }
            });
        });
        if dark != self.dark {
            self.set_dark(dark);
        }
        if allow != self.agent.is_some() {
            self.set_agent(allow);
        }
        if !open {
            self.settings_open = false;
            self.key_wait = None;
        }
    }

    fn screenshot_step(&mut self, ctx: &egui::Context) {
        let waiting = self.agent.is_some() && self.agent_last.is_empty();
        let Some(shot) = &mut self.shot else { return };
        shot.frame += 1;
        ctx.request_repaint();
        // with the agent allowed, the picture waits (up to ~20 s) for its first call
        if waiting && shot.waited < 1200 && shot.frame > 100 {
            shot.waited += 1;
            shot.frame = 100;
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        if shot.frame >= 120 && !shot.requested {
            shot.requested = true;
            let slot = shot.result.clone();
            ctx.request_screenshot(move |img| {
                *slot.lock().unwrap() = Some(img);
            });
        }
        let got = shot.result.lock().unwrap().take();
        if let Some(img) = got {
            let [w, h] = img.resolution();
            let mut bytes = Vec::with_capacity(w * h * 4);
            for px in img.pixels() {
                bytes.extend_from_slice(&px.to_array());
            }
            if let Some(dir) = shot.path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = image::save_buffer(&shot.path, &bytes, w as u32, h as u32, image::ColorType::Rgba8) {
                eprintln!("screenshot: {e}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if shot.frame > 1500 {
            eprintln!("screenshot: no picture after 1500 frames");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Current shortcut text for an action, or empty when unassigned.
    fn shortcut_text(&self, a: Action) -> String {
        self.keymap.get(a).map(|c| c.text().to_string()).unwrap_or_default()
    }

    /// Tooltip with the current shortcut in parentheses when assigned.
    fn tip_with_key(&self, text: &str, a: Action) -> String {
        match self.keymap.get(a) {
            Some(c) => format!("{text} ({})", c.text()),
            None => text.to_string(),
        }
    }

    fn remove_quick_bar(&mut self, idx: usize) {
        if idx < self.quick_bar.len() {
            self.quick_bar.remove(idx);
            save_setting("barra_rapida", keys::bar_to_json(&self.quick_bar));
        }
    }

    /// Run one named editor action (from a shortcut, menu or toolbar button).
    fn run_action(&mut self, a: Action) {
        match a {
            Action::New => self.new_doc(),
            Action::Open => self.files.show_for(Purpose::Import, ""),
            Action::Save => {
                let n = self.doc_name.clone();
                self.files.show_for(Purpose::SaveProject, &n);
            }
            Action::ExportPes => {
                let n = self.doc_name.clone();
                self.files.show_for(Purpose::ExportPes, &n);
            }
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            Action::Copy => self.copy(),
            Action::Cut => {
                self.copy();
                self.delete_selected();
            }
            Action::Paste => self.paste_action(None),
            Action::Duplicate => self.duplicate(),
            Action::Group => self.group_selected(),
            Action::Ungroup => self.ungroup_selected(),
            Action::SelectAll => {
                self.sel = self.pickable();
                let locked = self.items.iter().filter(|i| i.locked).count();
                if locked > 0 {
                    self.status = format!("Tudo selecionado, menos {locked} objeto(s) travado(s)");
                }
            }
            Action::Delete => {
                if let (Tool::Guide, Some((i, k))) = (self.tool, self.guide_ok(self.guide_sel)) {
                    self.delete_guide(i, k);
                } else if self.tool == Tool::Guide {
                    self.status = "Clique sobre uma linha de orientação para escolhê-la; depois Delete apaga só ela".into();
                } else if self.tool == Tool::Nodes && self.nodes_sel.len() > 1 {
                    self.delete_nodes();
                } else if self.tool == Tool::Nodes && self.node_sel.is_some() {
                    self.delete_node();
                } else {
                    self.delete_selected();
                }
            }
            Action::SelectTool => self.tool = Tool::Select,
            Action::NodesTool => self.tool = Tool::Nodes,
            Action::PenLine => {
                self.tool = Tool::Pen;
                self.pen.clear();
                self.status = "Linha/curva: clique para pontos retos, Enter termina".into();
            }
            Action::PenCurve => {
                self.tool = Tool::Pen;
                self.pen.clear();
                self.status = "Linha/curva: clique e arraste para puxar a curva, Enter termina".into();
            }
            Action::Pencil => self.tool = Tool::Pencil,
            Action::Knife => {
                self.tool = Tool::Knife;
                self.status = "Faca: arraste uma linha atravessando o objeto de um lado ao outro".into();
            }
            Action::Measure => {
                self.tool = if self.tool == Tool::Measure { Tool::Select } else { Tool::Measure };
                if self.tool == Tool::Measure {
                    self.status = "Medir: arraste de um ponto a outro".into();
                }
            }
            Action::ZoomIn => self.zoom = (self.zoom * 1.25).clamp(0.2, 120.0),
            Action::ZoomOut => self.zoom = (self.zoom / 1.25).clamp(0.2, 120.0),
            Action::ZoomFit => self.fit_pending = true,
            Action::ZoomReal => self.zoom = self.base_zoom(),
            Action::SewEarlier => self.order_move(1),
            Action::SewLater => self.order_move(2),
            Action::GroupColors => self.optimize_order(),
            Action::ToggleStitches => {
                self.show_stitches = !self.show_stitches;
                self.status = if self.show_stitches { "Mostrar pontos ligado" } else { "Mostrar pontos desligado" }.into();
            }
            Action::ToggleRealistic => {
                self.realistic = !self.realistic;
                self.status = if self.realistic { "Visual realista ligado" } else { "Visual realista desligado" }.into();
            }
            Action::ToggleGrid => {
                self.show_grid = !self.show_grid;
                self.status = if self.show_grid { "Grade ligada" } else { "Grade desligada" }.into();
            }
            Action::ToggleJumps => {
                self.show_jumps = !self.show_jumps;
                self.status = if self.show_jumps { "Mostrar saltos ligado" } else { "Mostrar saltos desligado" }.into();
            }
            Action::ToggleCuts => {
                self.show_cuts = !self.show_cuts;
                self.status = if self.show_cuts { "Mostrar cortes ligado" } else { "Mostrar cortes desligado" }.into();
            }
            Action::Play => {
                let n = self.stream.len();
                self.sim_playing = !self.sim_playing;
                if self.sim_playing && self.sim_pos >= n as f64 {
                    self.sim_pos = 0.0;
                }
            }
            Action::Center => {
                if !self.sel.is_empty() {
                    let c = self.sel_bbox().center();
                    self.transform_selected(Affine::translate(-c.x, -c.y));
                }
            }
            Action::MirrorH => {
                if !self.sel.is_empty() {
                    let c = self.sel_bbox().center();
                    self.transform_selected(Affine::scale_about(c, -1.0, 1.0));
                }
            }
            Action::MirrorV => {
                if !self.sel.is_empty() {
                    let c = self.sel_bbox().center();
                    self.transform_selected(Affine::scale_about(c, 1.0, -1.0));
                }
            }
            Action::Assistant => self.open_assistant(),
            Action::Settings => {
                self.settings_open = true;
                self.ai.check_programs();
            }
        }
    }

    /// Capture the next key press while Configurações is waiting for a shortcut.
    /// Returns true when waiting (so normal shortcuts do not fire).
    fn capture_shortcut(&mut self, ctx: &egui::Context) -> bool {
        let Some(act) = self.key_wait else { return false };
        if !self.settings_open {
            self.key_wait = None;
            return false;
        }
        let mut got: Option<(egui::Key, egui::Modifiers)> = None;
        ctx.input_mut(|i| {
            for e in &i.events {
                if let egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } = e {
                    got = Some((*key, merge_mods(*modifiers, i.modifiers)));
                    break;
                }
            }
            if got.is_some() {
                // consume the key press so nothing else acts on it
                i.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_)));
            }
        });
        let Some((key, em)) = got else { return true };
        if key == egui::Key::Escape && !em.command && !em.shift && !em.alt {
            self.key_wait = None;
            self.key_msg.clear();
            self.key_msg_err = false;
            return true;
        }
        let combo = Combo { command: em.command, shift: em.shift, alt: em.alt, key };
        if let Err(e) = combo.usable() {
            self.key_wait = None;
            self.key_msg = e.to_string();
            self.key_msg_err = true;
            return true;
        }
        let combo_txt = combo.text();
        match self.keymap.set(act, Some(combo)) {
            Ok(prev) => {
                self.key_wait = None;
                self.key_msg_err = false;
                self.key_msg = match prev {
                    Some(old) if old != act => format!("O atalho {combo_txt} era de {} e passou para {}.", old.label(), act.label()),
                    _ => String::new(),
                };
                save_setting("atalhos", self.keymap.to_json());
            }
            Err(e) => {
                self.key_wait = None;
                self.key_msg = e;
                self.key_msg_err = true;
            }
        }
        true
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.capture_shortcut(ctx) {
            return;
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (keys, copy, cut, paste) = ctx.input(|i| {
            let keys: Vec<(egui::Key, egui::Modifiers, bool)> = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key { key, pressed: true, repeat, modifiers, .. } => {
                        Some((*key, merge_mods(*modifiers, i.modifiers), *repeat))
                    }
                    _ => None,
                })
                .collect();
            let copy = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
            let cut = i.events.iter().any(|e| matches!(e, egui::Event::Cut));
            let paste = i.events.iter().find_map(|e| if let egui::Event::Paste(t) = e { Some(t.clone()) } else { None });
            (keys, copy, cut, paste)
        });
        if copy {
            self.run_action(Action::Copy);
        }
        if cut {
            self.run_action(Action::Cut);
        }
        let mut pasted = paste.is_some();
        if let Some(t) = paste {
            self.paste_text(&t);
        }
        for (k, m, repeat) in keys {
            use egui::Key::*;
            match k {
                Backspace if !m.command && !m.alt => self.run_action(Action::Delete),
                Z if m.command && m.shift && !m.alt => self.run_action(Action::Redo),
                Escape => {
                    if self.colors_dlg.is_some() {
                        self.colors_dlg = None;
                    } else if self.batch.open {
                        self.batch.open = false;
                    } else if self.welcome_open {
                        self.welcome_open = false;
                    } else if self.recovery_open {
                        self.recovery_open = false;
                    } else if self.order_drag.is_some() {
                        self.order_drag = None;
                        self.status = "Movimento cancelado".into();
                    } else if !self.pen.is_empty() {
                        self.pen.clear();
                    } else if self.tool == Tool::Measure && self.measure.is_some() {
                        self.measure = None;
                        self.status = "Medida apagada".into();
                    } else if self.guide_ok(self.guide_sel).is_some() {
                        self.guide_sel = None;
                        self.status = "Linha de orientação desmarcada".into();
                    } else {
                        self.sel.clear();
                        self.node_sel = None;
                        self.tool = Tool::Select;
                    }
                }
                Enter if self.tool == Tool::Pen => self.finish_pen(false),
                Tab if self.items.iter().any(|i| !i.locked) => {
                    let n = self.items.len();
                    let mut next = match self.sel.last().copied() {
                        Some(c) if m.shift => (c + n - 1) % n,
                        Some(c) => (c + 1) % n,
                        None => 0,
                    };
                    for _ in 0..n {
                        if !self.items[next].locked {
                            break;
                        }
                        next = if m.shift { (next + n - 1) % n } else { (next + 1) % n };
                    }
                    self.sel = vec![next];
                    self.expand_groups();
                    self.node_sel = None;
                    self.run_pick = 0;
                }
                ArrowLeft | ArrowRight | ArrowUp | ArrowDown if !self.sel.is_empty() || !self.nodes_sel.is_empty() => {
                    let s = if m.shift { ARROW_STEP_BIG } else { ARROW_STEP };
                    let (dx, dy) = match k {
                        ArrowLeft => (-s, 0.0),
                        ArrowRight => (s, 0.0),
                        ArrowUp => (0.0, -s),
                        _ => (0.0, s),
                    };
                    if self.tool == Tool::Nodes && (!self.nodes_sel.is_empty() || self.node_sel.is_some()) {
                        self.move_nodes(dx, dy);
                    } else {
                        self.transform_selected(Affine::translate(dx, dy));
                    }
                }
                _ => {
                    let combo = Combo { command: m.command, shift: m.shift, alt: m.alt, key: k };
                    if let Some(act) = self.keymap.find(&combo) {
                        if (act == Action::Copy && copy) || (act == Action::Cut && cut) || (act == Action::Paste && pasted) {
                            continue;
                        }
                        if repeat && (is_toggle_action(act) || act == Action::Paste) {
                            continue;
                        }
                        if act == Action::Paste {
                            pasted = true;
                        }
                        self.run_action(act);
                    }
                }
            }
        }
    }

    fn ribbon(&mut self, ui: &mut egui::Ui) {
        let fill = self.theme().ribbon;
        egui::Panel::top("ribbon").frame(egui::Frame::NONE.fill(fill).inner_margin(4)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.menu_button(RichText::new("☰ Arquivo").strong(), |ui| {
                    if ui.add(egui::Button::new("🗋 Novo").shortcut_text(self.shortcut_text(Action::New))).clicked() {
                        self.run_action(Action::New);
                        ui.close();
                    }
                    if ui.add(egui::Button::new("📂 Abrir / importar…").shortcut_text(self.shortcut_text(Action::Open))).clicked() {
                        self.run_action(Action::Open);
                        ui.close();
                    }
                    if ui
                        .add_enabled(self.scan_rx.is_none(), egui::Button::new("Ler do scanner…"))
                        .on_hover_text("Digitaliza uma imagem do scanner para transformar em pontos de bordado")
                        .clicked()
                    {
                        self.start_scan();
                        ui.close();
                    }
                    ui.menu_button("🕒 Abrir recente", |ui| {
                        if self.recent.is_empty() {
                            ui.label(RichText::new("Nenhum arquivo recente").weak());
                        } else {
                            let mut pick: Option<PathBuf> = None;
                            for p in self.recent.clone() {
                                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string());
                                let exists = p.exists();
                                let label = if exists { name } else { format!("{name} (não encontrado)") };
                                if ui.add_enabled(exists, egui::Button::new(label)).on_hover_text(p.display().to_string()).clicked() {
                                    pick = Some(p);
                                    ui.close();
                                }
                            }
                            ui.separator();
                            if ui.button("Limpar lista").clicked() {
                                self.clear_recent();
                                ui.close();
                            }
                            if let Some(p) = pick {
                                self.open_path(p);
                            }
                        }
                    });
                    if ui.button("🏠 Tela de início…").clicked() {
                        self.welcome_hoop = self.default_hoop;
                        self.welcome_open = true;
                        ui.close();
                    }
                    if ui.add(egui::Button::new("💾 Salvar projeto…").shortcut_text(self.shortcut_text(Action::Save))).clicked() {
                        self.run_action(Action::Save);
                        ui.close();
                    }
                    ui.separator();
                    if ui.add(egui::Button::new("⮊ Exportar PES…").shortcut_text(self.shortcut_text(Action::ExportPes))).clicked() {
                        self.run_action(Action::ExportPes);
                        ui.close();
                    }
                    ui.menu_button("⮊ Exportar em outro formato", |ui| {
                        self.export_other_menu(ui);
                    });
                    if ui
                        .button("Converter pasta de bordados…")
                        .on_hover_text("Converte todos os arquivos de bordado de uma pasta para outro formato")
                        .clicked()
                    {
                        self.batch.open = true;
                        self.batch.cached_folder = None;
                        self.batch.report = None;
                        self.batch.error = None;
                        ui.close();
                    }
                    ui.separator();
                    let mut allow = self.agent.is_some();
                    if ui
                        .checkbox(&mut allow, "Permitir agente de IA")
                        .on_hover_text("Um agente de IA ligado pelo MCP passa a trabalhar neste desenho, ao vivo. Só programas deste computador e deste usuário conseguem se conectar. Tudo o que ele fizer pode ser desfeito.")
                        .changed()
                    {
                        self.set_agent(allow);
                    }
                    if ui
                        .add(egui::Button::new("💬 Assistente de IA…").shortcut_text(self.shortcut_text(Action::Assistant)))
                        .on_hover_text("Escreva um pedido e escolha o agente; ele trabalha neste desenho")
                        .clicked()
                    {
                        self.run_action(Action::Assistant);
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .button("Cartelas de linha…")
                        .on_hover_text("Escolher, criar, editar, importar e exportar cartelas de cores de linha.")
                        .clicked()
                    {
                        self.open_charts_window(None);
                        ui.close();
                    }
                    if ui
                        .button("Trocar cores para outra cartela…")
                        .on_hover_text("Troca cada cor do desenho pela mais parecida de outra cartela.")
                        .clicked()
                    {
                        self.open_swap_window(None);
                        ui.close();
                    }
                    if ui.add(egui::Button::new("⚙ Configurações…").shortcut_text(self.shortcut_text(Action::Settings))).clicked() {
                        self.run_action(Action::Settings);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Sair").clicked() {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                ui.separator();
                // quick access toolbar
                let mut run_act: Option<Action> = None;
                let mut remove_idx: Option<usize> = None;
                let mut open_bar_cfg = false;
                #[cfg(test)]
                self.quick_bar_rects.clear();
                let bar = self.quick_bar.clone();
                for (idx, a) in bar.into_iter().enumerate() {
                    let tip = self.tip_with_key(a.label(), a);
                    let resp = small(ui, a.icon()).on_hover_text(tip);
                    #[cfg(test)]
                    self.quick_bar_rects.push(resp.rect);
                    if resp.clicked() {
                        run_act = Some(a);
                    }
                    resp.context_menu(|ui| {
                        if ui.button("Tirar da barra").clicked() {
                            remove_idx = Some(idx);
                            ui.close();
                        }
                        if ui.button("Personalizar…").clicked() {
                            open_bar_cfg = true;
                            ui.close();
                        }
                    });
                }
                if let Some(a) = run_act {
                    self.run_action(a);
                }
                if let Some(idx) = remove_idx {
                    self.remove_quick_bar(idx);
                }
                if open_bar_cfg {
                    self.settings_open = true;
                    self.open_bar_sec = true;
                    self.ai.check_programs();
                }
                ui.separator();
                for (t, label) in [(Tab::Home, "Início"), (Tab::Arrange, "Organizar"), (Tab::Image, "Imagem"), (Tab::View, "Exibir"), (Tab::Shape, "Forma")] {
                    ui.selectable_value(&mut self.tab, t, RichText::new(label).size(14.0));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut dark = self.dark;
                    if ui.selectable_label(dark, if dark { "☾" } else { "☀" }).on_hover_text("Tema escuro / claro").clicked() {
                        dark = !dark;
                        self.set_dark(dark);
                    }
                    let c = ui.visuals().weak_text_color();
                    ui.label(RichText::new(format!("{}  —  OpenStitch", self.doc_name)).color(c));
                });
            });
            ui.add_space(2.0);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.horizontal_top(|ui| match self.tab {
                Tab::Home => self.tab_home(ui),
                Tab::Arrange => self.tab_arrange(ui),
                Tab::Image => self.tab_image(ui),
                Tab::View => self.tab_view(ui),
                Tab::Shape => self.tab_shape(ui),
            });
        });
    }

    fn tab_home(&mut self, ui: &mut egui::Ui) {
        group(ui, "Selecionar", |ui| {
            let tip = self.tip_with_key("Selecionar", Action::SelectTool);
            if big(ui, "⬉", "Selecionar", self.tool == Tool::Select).on_hover_text(tip).clicked() {
                self.run_action(Action::SelectTool);
            }
        });
        group(ui, "Área de transferência", |ui| {
            ui.vertical(|ui| {
                let tip = self.tip_with_key("Recortar", Action::Cut);
                if small(ui, "✂ Recortar").on_hover_text(tip).clicked() {
                    self.run_action(Action::Cut);
                }
                let tip = self.tip_with_key("Copiar", Action::Copy);
                if small(ui, "🗐 Copiar").on_hover_text(tip).clicked() {
                    self.run_action(Action::Copy);
                }
                let tip = self.tip_with_key("Colar objetos ou imagem da área de transferência", Action::Paste);
                if small(ui, "📋 Colar").on_hover_text(tip).clicked() {
                    self.run_action(Action::Paste);
                }
            });
            ui.vertical(|ui| {
                let tip = self.tip_with_key("Duplicar", Action::Duplicate);
                if small(ui, "📑 Duplicar").on_hover_text(tip).clicked() {
                    self.run_action(Action::Duplicate);
                }
                let tip = self.tip_with_key("Excluir", Action::Delete);
                if small(ui, "🗑 Excluir").on_hover_text(tip).clicked() {
                    self.run_action(Action::Delete);
                }
                if small(ui, "🖌 Colar atributos").on_hover_text("Aplica a costura do objeto copiado aos selecionados").clicked() {
                    self.paste_attributes();
                }
            });
        });
        group(ui, "Ferramentas", |ui| {
            if big(ui, "A", "Texto", self.tool == Tool::Text).clicked() {
                self.tool = Tool::Text;
                self.side = Side::Text;
                self.reveal_panel(WhichPanel::Side);
            }
            if big(ui, "▭", "Retângulo", self.tool == Tool::Rect).on_hover_text("Arraste para desenhar; com Shift sai um quadrado. Cantos arredondados: aba Forma").clicked() {
                self.tool = Tool::Rect;
            }
            if big(ui, "◯", "Elipse", self.tool == Tool::Ellipse).on_hover_text("Arraste para desenhar; com Shift sai um círculo").clicked() {
                self.tool = Tool::Ellipse;
            }
            if big(ui, "◔", "Arco", self.tool == Tool::Arc).on_hover_text("Arco, leque ou corda: escolha o tipo e os ângulos na aba Forma, depois arraste. Shift: circular").clicked() {
                self.tool = Tool::Arc;
            }
            let tip = self.tip_with_key("Linha/curva", Action::PenLine);
            if big(ui, "✒", "Linha/curva", self.tool == Tool::Pen).on_hover_text(tip).clicked() {
                self.tool = Tool::Pen;
                self.pen.clear();
            }
            let tip = self.tip_with_key("Desenhe à mão livre; o traço é suavizado ao soltar. Terminando perto do começo, fecha a forma", Action::Pencil);
            if big(ui, "✏", "Lápis", self.tool == Tool::Pencil).on_hover_text(tip).clicked() {
                self.run_action(Action::Pencil);
            }
            if big(ui, "↗", "Orientação", self.tool == Tool::Guide)
                .on_hover_text("Orientação manual: arraste linhas atravessando o objeto; os pontos seguem cada linha e mudam suavemente entre elas. Botão direito sobre uma linha apaga.")
                .clicked()
            {
                self.tool = Tool::Guide;
                self.side = Side::Sewing;
            }
            let tip = self.tip_with_key("Faca: arraste uma linha atravessando o objeto para cortá-lo em pedaços. Com objetos selecionados, corta só eles; sem seleção, corta tudo o que a linha atravessar. Shift: ângulos de 15 em 15°.", Action::Knife);
            if big(ui, "🔪", "Faca", self.tool == Tool::Knife).on_hover_text(tip).clicked() {
                self.run_action(Action::Knife);
            }
            ui.vertical(|ui| {
                let tip = self.tip_with_key("Aproximar", Action::ZoomIn);
                if small(ui, "🔍+ Aproximar").on_hover_text(tip).clicked() {
                    self.run_action(Action::ZoomIn);
                }
                let tip = self.tip_with_key("Afastar", Action::ZoomOut);
                if small(ui, "🔍− Afastar").on_hover_text(tip).clicked() {
                    self.run_action(Action::ZoomOut);
                }
                if small(ui, if self.tool == Tool::Pan { "✋ Mover vista ✔" } else { "✋ Mover vista" }).clicked() {
                    self.tool = Tool::Pan;
                }
            });
        });
        group(ui, "Importar", |ui| {
            let tip = self.tip_with_key("Bordados (PES, DST, JEF e outros), SVG, WMF, EMF, imagens e projetos (botão direito: scanner e conversão de pasta)", Action::Open);
            let resp = big(ui, "⮈", "Importar", false).on_hover_text(tip);
            if resp.clicked() {
                self.run_action(Action::Open);
            }
            resp.context_menu(|ui| {
                if ui
                    .add_enabled(self.scan_rx.is_none(), egui::Button::new("Ler do scanner…"))
                    .on_hover_text("Digitaliza uma imagem do scanner para transformar em pontos de bordado")
                    .clicked()
                {
                    self.start_scan();
                    ui.close();
                }
                if ui
                    .button("Converter pasta de bordados…")
                    .on_hover_text("Converte todos os arquivos de bordado de uma pasta para outro formato")
                    .clicked()
                {
                    self.batch.open = true;
                    self.batch.cached_folder = None;
                    self.batch.report = None;
                    self.batch.error = None;
                    ui.close();
                }
            });
            let on = self.left_tab == LeftTab::Shapes && self.panels.order.shown;
            if big(ui, "★", "Formas", on).on_hover_text("Biblioteca de formas prontas (estrelas, corações, setas, flores, animais…): clique ou arraste para a tela").clicked() {
                if !self.panels.order.shown {
                    self.left_tab = LeftTab::Shapes;
                    self.reveal_panel(WhichPanel::Order);
                } else {
                    self.left_tab = if self.left_tab == LeftTab::Shapes { LeftTab::Order } else { LeftTab::Shapes };
                    if self.left_tab == LeftTab::Shapes {
                        self.reveal_panel(WhichPanel::Order);
                    }
                }
            }
        });
        group(ui, "Editar", |ui| {
            ui.vertical(|ui| {
                if small(ui, "↻ Girar 90°").clicked() {
                    let c = self.sel_bbox().center();
                    self.transform_selected(Affine::rotate_about(c, std::f64::consts::FRAC_PI_2));
                }
                let tip = self.tip_with_key("Espelhar horizontal", Action::MirrorH);
                if small(ui, "↔ Espelhar horizontal").on_hover_text(tip).clicked() {
                    self.run_action(Action::MirrorH);
                }
                let tip = self.tip_with_key("Espelhar vertical", Action::MirrorV);
                if small(ui, "↕ Espelhar vertical").on_hover_text(tip).clicked() {
                    self.run_action(Action::MirrorV);
                }
            });
            ui.vertical(|ui| {
                let tip = self.tip_with_key("Centralizar", Action::Center);
                if small(ui, "🎯 Centralizar").on_hover_text(tip).clicked() {
                    self.run_action(Action::Center);
                }
                let tip = self.tip_with_key("Otimizar ordem", Action::GroupColors);
                if small(ui, "🎨 Otimizar ordem").on_hover_text(tip).clicked() {
                    self.run_action(Action::GroupColors);
                }
                let tip = self.tip_with_key("Ajustar à tela", Action::ZoomFit);
                if small(ui, "⛶ Ajustar à tela").on_hover_text(tip).clicked() {
                    self.run_action(Action::ZoomFit);
                }
            });
        });
        group(ui, "Objetos", |ui| {
            ui.vertical(|ui| {
                if small(ui, "✂ Separar objetos").on_hover_text("Divide a forma selecionada em objetos que podem ser editados um a um").clicked() {
                    self.break_apart();
                }
                if small(ui, "🔗 Combinar objetos").on_hover_text("Guarda os objetos selecionados num só, sem mudar o desenho de cada um (para fundir as áreas, use Organizar → Unir)").clicked() {
                    self.combine();
                }
                let tip = self.tip_with_key("Arraste uma linha atravessando o objeto para cortá-lo em pedaços", Action::Knife);
                if small(ui, "🔪 Faca").on_hover_text(tip).clicked() {
                    self.run_action(Action::Knife);
                }
                ui.label(RichText::new("Tab: próximo objeto").small());
            });
            ui.vertical(|ui| {
                let tip = self.tip_with_key("Agrupar", Action::Group);
                if small(ui, "▣ Agrupar").on_hover_text(tip).clicked() {
                    self.run_action(Action::Group);
                }
                let tip = self.tip_with_key("Num bordado PES de várias cores, separa por cor", Action::Ungroup);
                if small(ui, "⬚ Desagrupar").on_hover_text(tip).clicked() {
                    self.run_action(Action::Ungroup);
                }
                if small(ui, "🎨 Dividir por cor").on_hover_text("Separa um bordado em um objeto por cor").clicked() {
                    self.divide_by_color();
                }
            });
        });
        group(ui, "Bordado", |ui| {
            if big(ui, "⚙", "Bastidor", false).on_hover_text("Configurações do desenho").clicked() {
                self.design_dlg = true;
            }
            let tip = self.tip_with_key("Exportar PES (botão direito: outros formatos)", Action::ExportPes);
            let resp = big(ui, "⮊", "Salvar PES", false).on_hover_text(tip);
            if resp.clicked() {
                self.run_action(Action::ExportPes);
            }
            resp.context_menu(|ui| {
                self.export_other_menu(ui);
            });
        });
    }

    fn export_other_menu(&mut self, ui: &mut egui::Ui) {
        #[cfg(test)]
        self.export_menu_formats.clear();
        for fmt in Format::ALL.iter().copied().filter(|&f| f != Format::Pes && f.can_write()) {
            #[cfg(test)]
            self.export_menu_formats.push(fmt);
            if ui.button(format!("{}…", fmt.label())).on_hover_text(fmt.hint()).clicked() {
                let n = self.doc_name.clone();
                self.files.show_for(Purpose::Export(fmt), &n);
                ui.close();
            }
        }
    }

    fn tab_image(&mut self, ui: &mut egui::Ui) {
        group(ui, "Imagem de fundo", |ui| {
            if big(ui, "🖼", "Abrir modelo", false).on_hover_text("Imagem de fundo para desenhar por cima").clicked() {
                self.files.show_for(Purpose::TemplateImage, "");
            }
            let mut remove = false;
            if let Some(t) = &mut self.template {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut t.visible, "Mostrar modelo");
                        ui.separator();
                        ui.selectable_value(&mut t.above, false, "Por baixo")
                            .on_hover_text("A imagem fica por baixo dos pontos do bordado");
                        ui.selectable_value(&mut t.above, true, "Por cima")
                            .on_hover_text("A imagem fica por cima dos pontos do bordado (com opacidade, para conferir o desenho)");
                    });
                    ui.add(egui::Slider::new(&mut t.opacity, 0.05..=1.0).text("Opacidade"));
                    ui.add(egui::Slider::new(&mut t.width_mm, 10.0..=400.0).text("Largura mm"));
                    ui.label(RichText::new("Alt + arrastar move a imagem").small());
                });
                if small(ui, "🗑 Remover modelo").clicked() {
                    remove = true;
                }
            }
            if remove {
                self.template = None;
            }
        });
        group(ui, "Assistente de pontos", |ui| {
            if big(ui, "✨", "Imagem → pontos", false).on_hover_text("Transforma uma imagem PNG/JPG em pontos de bordado").clicked() {
                self.files.show_for(Purpose::Import, "");
            }
        });
    }

    /// Round dial (~44 px) to pick where the light comes from in realistic view.
    fn light_dial(&mut self, ui: &mut egui::Ui) {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(44.0, 44.0), Sense::click_and_drag());
        if resp.clicked() || resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let v = pos - rect.center();
                if v.length_sq() > 1.0 {
                    self.look.light_deg = (v.x as f64).atan2(-(v.y as f64)).to_degrees().rem_euclid(360.0).round().rem_euclid(360.0);
                }
            }
        }
        let c = rect.center();
        let r = 16.5f32;
        let lv = self.look.light();
        let dot = c + egui::vec2(lv.x as f32, lv.y as f32) * r;
        let p = ui.painter();
        let vis = ui.visuals();
        p.circle_filled(c, r, vis.extreme_bg_color);
        p.circle_stroke(c, r, Stroke::new(1.2, vis.widgets.inactive.fg_stroke.color));
        p.text(c, Align2::CENTER_CENTER, "Luz", FontId::proportional(10.0), vis.weak_text_color());
        p.circle_filled(dot, 4.2, Color32::from_rgb(250, 195, 50));
        p.circle_stroke(dot, 4.2, Stroke::new(1.0, Color32::from_rgb(120, 80, 10)));
        resp.on_hover_text(format!("Direção da luz: {:.0}° (clique ou arraste para girar)", self.look.light_deg));
    }

    fn tab_view(&mut self, ui: &mut egui::Ui) {
        let u = self.units;
        group(ui, "Visualização", |ui| {
            ui.vertical(|ui| {
                let tip = self.tip_with_key("Mostrar pontos", Action::ToggleStitches);
                ui.checkbox(&mut self.show_stitches, "Mostrar pontos").on_hover_text(tip);
                let tip = self.tip_with_key("Visual realista", Action::ToggleRealistic);
                ui.checkbox(&mut self.realistic, "Visual realista").on_hover_text(tip);
                let mut dark = self.dark;
                if ui.checkbox(&mut dark, "Tema escuro").changed() {
                    self.set_dark(dark);
                }
            });
            ui.vertical(|ui| {
                ui.checkbox(&mut self.show_outlines, "Mostrar contornos");
                let tip = self.tip_with_key("Linhas vermelhas onde a agulha anda sem costurar", Action::ToggleJumps);
                ui.checkbox(&mut self.show_jumps, "Mostrar saltos").on_hover_text(tip);
                let tip = self.tip_with_key("Tesoura onde a máquina corta a linha antes de ir para outra parte da mesma cor", Action::ToggleCuts);
                ui.checkbox(&mut self.show_cuts, format!("Mostrar cortes ({})", self.cuts.len())).on_hover_text(tip);
            });
        });
        group(ui, "Visual realista", |ui| {
            let before = self.look;
            ui.add_enabled_ui(self.realistic, |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().slider_width = 58.0;
                        ui.horizontal(|ui| {
                            ui.label("Espessura").on_hover_text("Espessura da linha. Só muda o desenho na tela, não os pontos");
                            ui.add(
                                egui::Slider::new(&mut self.look.thread_mm, render::THREAD_RANGE.0..=render::THREAD_RANGE.1)
                                    .fixed_decimals(2)
                                    .suffix(" mm"),
                            )
                            .on_hover_text("Só muda o desenho na tela, não os pontos");
                        });
                        ui.horizontal(|ui| {
                            ui.label("Brilho");
                            let mut pct = self.look.shine * 100.0;
                            if ui
                                .add(
                                    egui::Slider::new(&mut pct, (render::SHINE_RANGE.0 * 100.0)..=(render::SHINE_RANGE.1 * 100.0))
                                        .fixed_decimals(0)
                                        .suffix("%"),
                                )
                                .changed()
                            {
                                self.look.shine = pct / 100.0;
                            }
                            if ui
                                .add_enabled(self.look != render::Look::default(), egui::Button::new("Padrão").small())
                                .on_hover_text("Restaura espessura, brilho e direção da luz padrão")
                                .clicked()
                            {
                                self.look = render::Look::default();
                            }
                        });
                    });
                    self.light_dial(ui);
                });
            });
            self.look = self.look.clamped();
            if self.look != before {
                self.look_dirty = true;
            }
            if self.look_dirty && !ui.input(|i| i.pointer.any_down()) {
                save_look(self.look);
                self.look_dirty = false;
            }
        });
        group(ui, "Grade", |ui| {
            ui.vertical(|ui| {
                let tip = self.tip_with_key("Mostrar grade", Action::ToggleGrid);
                ui.checkbox(&mut self.show_grid, "Mostrar grade").on_hover_text(tip);
                ui.checkbox(&mut self.snap, "Ajustar à grade");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.grid_lines, "Em linhas").on_hover_text("Grade em linhas (uma mais forte a cada 5) em vez de pontos; o centro do bastidor fica marcado pelos eixos");
                    ui.add(len_drag(&mut self.grid_mm, u).range(1.0..=50.0)).on_hover_text("Espaço da grade");
                });
            });
        });
        group(ui, "Linhas-guia", |ui| {
            ui.vertical(|ui| {
                ui.checkbox(&mut self.show_guides, "Mostrar").on_hover_text("Arraste da régua (em cima ou à esquerda) para criar uma linha-guia; arraste-a de volta para a régua para apagar");
                ui.checkbox(&mut self.snap_guides, "Encostar").on_hover_text("Objetos arrastados e pontos desenhados encostam nas linhas-guia próximas");
                let n = self.guides.x.len() + self.guides.y.len();
                if ui.add_enabled(n > 0, egui::Button::new(format!("🗑 Apagar ({n})")).small()).clicked() {
                    self.guides = RulerGuides::default();
                    self.edits += 1;
                    self.status = "Linhas-guia apagadas".into();
                }
            });
        });
        group(ui, "Medidas", |ui| {
            let tip = self.tip_with_key("Arraste entre dois pontos para ver a distância e o ângulo. As pontas encostam nos pontos dos contornos; Shift: ângulos de 15 em 15°; Esc apaga", Action::Measure);
            if big(ui, "📏", "Medir", self.tool == Tool::Measure).on_hover_text(tip).clicked() {
                self.run_action(Action::Measure);
            }
            ui.vertical(|ui| {
                let mut units = self.units;
                egui::ComboBox::from_id_salt("units").selected_text(units.label()).width(130.0).show_ui(ui, |ui| {
                    for k in [Units::Mm, Units::Inch] {
                        ui.selectable_value(&mut units, k, k.label());
                    }
                });
                if units != self.units {
                    self.units = units;
                    self.calib_measured = calib_bar_mm(units);
                    save_setting("unidades", units.key());
                    self.status = format!("Medidas em {}", units.label().to_lowercase());
                }
                if small(ui, "📐 Calibrar tela…").on_hover_text("Ajuste o tamanho real: meça uma barra da tela com uma régua de verdade").clicked() {
                    self.calib_open = true;
                    self.calib_measured = calib_bar_mm(self.units);
                }
            });
        });
        group(ui, "Zoom", |ui| {
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    let tip = self.tip_with_key("Aproximar", Action::ZoomIn);
                    if small(ui, "🔍+").on_hover_text(tip).clicked() {
                        self.run_action(Action::ZoomIn);
                    }
                    let tip = self.tip_with_key("Afastar", Action::ZoomOut);
                    if small(ui, "🔍−").on_hover_text(tip).clicked() {
                        self.run_action(Action::ZoomOut);
                    }
                    let tip = self.tip_with_key("Tamanho real (exato depois de calibrar a tela em Medidas → Calibrar)", Action::ZoomReal);
                    if small(ui, "1:1").on_hover_text(tip).clicked() {
                        self.run_action(Action::ZoomReal);
                    }
                });
                ui.horizontal(|ui| {
                    let tip = self.tip_with_key("Ajustar à tela", Action::ZoomFit);
                    if small(ui, "⛶ Ajustar").on_hover_text(tip).clicked() {
                        self.run_action(Action::ZoomFit);
                    }
                    if small(ui, if self.overview { "🗺 Referência ✔" } else { "🗺 Referência" }).on_hover_text("Janela de referência: o desenho inteiro pequeno, com a área visível; clique ou arraste nela para ir a outra parte").clicked() {
                        self.overview = !self.overview;
                    }
                });
                ui.menu_button("🗔 Painéis", |ui| {
                    let before = self.panels;
                    ui.checkbox(&mut self.panels.order.shown, WhichPanel::Order.title());
                    ui.checkbox(&mut self.panels.side.shown, WhichPanel::Side.title());
                    ui.separator();
                    if ui.button("Painéis no lugar").on_hover_text("Volta os dois painéis para os lados padrão").clicked() {
                        self.panels = Panels::default();
                        self.order_rt.reset_transient();
                        self.side_rt.reset_transient();
                        ui.close();
                    }
                    if self.panels != before {
                        save_setting("paineis", self.panels.to_json());
                    }
                });
            });
        });
        group(ui, "Bastidor e tecido", |ui| {
            ui.vertical(|ui| {
                self.hoop_combo(ui);
                self.tecido_row(ui, "ribbon_tecido");
            });
        });
    }

    fn hoop_combo(&mut self, ui: &mut egui::Ui) {
        let cur = HOOPS
            .iter()
            .find(|h| h.1 == self.hoop.w && h.2 == self.hoop.h)
            .map(|h| h.0.to_string())
            .unwrap_or_else(|| format!("{} × {} mm", self.hoop.w, self.hoop.h));
        let hoops = hoops_for(&self.maquina);
        egui::ComboBox::from_id_salt("hoop").selected_text(cur).width(124.0).show_ui(ui, |ui| {
            for h in hoops {
                if ui.selectable_label(self.hoop.w == h.1 && self.hoop.h == h.2, h.0).clicked() {
                    if self.hoop.w != h.1 || self.hoop.h != h.2 {
                        self.hoop = Hoop { w: h.1, h: h.2 };
                        self.fit_pending = true;
                        self.edits += 1;
                    }
                }
            }
        });
        if !hoop_fits(maquina(&self.maquina), self.hoop.w, self.hoop.h) {
            ui.label(RichText::new("Este bastidor é maior que a máquina escolhida.").small().color(Color32::from_rgb(220, 140, 40)));
        }
    }

    fn tecido_row(&mut self, ui: &mut egui::Ui, id_salt: &str) {
        let general_tip = "Tipo de tecido: ajusta densidade, base e compensação de todos os objetos ao gerar os pontos.";
        let mut picked: Option<Tecido> = None;
        ui.horizontal(|ui| {
            ui.label("Tecido").on_hover_text(general_tip);
            egui::ComboBox::from_id_salt(id_salt)
                .selected_text(self.tecido.nome())
                .width(78.0)
                .show_ui(ui, |ui| {
                    for t in Tecido::ALL {
                        if ui.selectable_label(self.tecido == t, t.nome()).on_hover_text(t.dica()).clicked() {
                            picked = Some(t);
                        }
                    }
                })
                .response
                .on_hover_text(general_tip);
        });
        if let Some(t) = picked {
            self.set_tecido(t);
        }
    }

    fn set_tecido(&mut self, t: Tecido) {
        if self.tecido != t {
            self.tecido = t;
            self.cache.set_tecido(t);
            self.changed();
            self.rebuild();
            self.status = format!("Tecido: {}", t.nome());
        }
    }

    fn tab_arrange(&mut self, ui: &mut egui::Ui) {
        group(ui, "Seleção", |ui| {
            if big(ui, "◯", "Laço", self.lasso)
                .on_hover_text("Ligado: arraste desenhando uma volta livre em torno do que quer escolher (objetos, ou pontos com Editar pontos). Desligado: arraste um retângulo.")
                .clicked()
            {
                self.lasso = !self.lasso;
                if self.tool != Tool::Nodes {
                    self.tool = Tool::Select;
                }
            }
            ui.vertical(|ui| {
                let any_locked = self.items.iter().any(|i| i.locked);
                if small(ui, "🔒 Travar").on_hover_text("Os objetos selecionados não podem mais ser escolhidos nem movidos (o cadeado na lista de ordem destrava)").clicked() {
                    let s = self.sel.clone();
                    self.set_lock(s, true);
                }
                if ui.add_enabled(any_locked, egui::Button::new("🔓 Destravar tudo").small()).on_hover_text("Destrava todos os objetos travados").clicked() {
                    let all: Vec<usize> = (0..self.items.len()).filter(|&i| self.items[i].locked).collect();
                    self.set_lock(all, false);
                }
                ui.label(RichText::new("Setas: 0,5 mm · Shift: 5 mm").small());
            });
        });
        group(ui, "Formas", |ui| {
            if big(ui, "⬤", "Unir", false).on_hover_text("Funde as formas fechadas selecionadas numa só, com o contorno de fora (o que se sobrepõe vira uma área só)").clicked() {
                self.weld_sel();
            }
            if big(ui, "◐", "Interseção", false).on_hover_text("Deixa só a parte que todas as formas selecionadas cobrem").clicked() {
                self.intersect_sel();
            }
            ui.vertical(|ui| {
                if small(ui, "✂ Remover sobreposição").on_hover_text("Recorta de cada forma selecionada o que as de cima (também selecionadas) cobrem, para não bordar duas vezes no mesmo lugar").clicked() {
                    self.remove_overlap_sel();
                }
                if small(ui, "◌ Região → linha").on_hover_text("A área preenchida vira só o contorno costurado").clicked() {
                    self.region_to_line_sel();
                }
                if small(ui, "☰ Linhas paralelas…").on_hover_text("Cria contornos a uma distância fixa, por fora ou por dentro da forma").clicked() {
                    self.open_arrange(ArrKind::Offset);
                }
            });
        });
        group(ui, "Cópias", |ui| {
            if big(ui, "↔", "Espelhada", self.arr.open && self.arr.kind == ArrKind::Mirror).on_hover_text("Uma cópia virada, encostada ao lado escolhido").clicked() {
                self.open_arrange(ArrKind::Mirror);
            }
            if big(ui, "➡", "Em linha", self.arr.open && self.arr.kind == ArrKind::Line).on_hover_text("Cópias em fila, com espaço e ângulo").clicked() {
                self.open_arrange(ArrKind::Line);
            }
            if big(ui, "▦", "Em grade", self.arr.open && self.arr.kind == ArrKind::Grid).on_hover_text("Cópias em linhas e colunas").clicked() {
                self.open_arrange(ArrKind::Grid);
            }
            if big(ui, "◎", "Em círculo", self.arr.open && self.arr.kind == ArrKind::Circle).on_hover_text("Cópias em volta de um círculo ou elipse, girando junto ou não").clicked() {
                self.open_arrange(ArrKind::Circle);
            }
            if big(ui, "✿", "Floral", self.arr.open && self.arr.kind == ArrKind::Floral).on_hover_text("Uma pétala vira flor: cópias em volta de um centro, unidas numa forma").clicked() {
                self.open_arrange(ArrKind::Floral);
            }
        });
    }

    fn tab_shape(&mut self, ui: &mut egui::Ui) {
        let u = self.units;
        group(ui, "Selecionar", |ui| {
            let tip = self.tip_with_key("Selecionar", Action::SelectTool);
            if big(ui, "⬉", "Selecionar", self.tool == Tool::Select).on_hover_text(tip).clicked() {
                self.run_action(Action::SelectTool);
            }
            let tip = self.tip_with_key("Editar pontos", Action::NodesTool);
            if big(ui, "◆", "Editar pontos", self.tool == Tool::Nodes).on_hover_text(tip).clicked() {
                self.run_action(Action::NodesTool);
            }
        });
        group(ui, "Desenhar", |ui| {
            if big(ui, "▭", "Retângulo", self.tool == Tool::Rect).on_hover_text("Arraste; Shift faz um quadrado").clicked() {
                self.tool = Tool::Rect;
            }
            if big(ui, "◔", "Arco", self.tool == Tool::Arc).on_hover_text("Arraste a caixa do arco; Shift deixa circular").clicked() {
                self.tool = Tool::Arc;
            }
            let tip = self.tip_with_key("Traço à mão livre, suavizado ao soltar", Action::Pencil);
            if big(ui, "✏", "Lápis", self.tool == Tool::Pencil).on_hover_text(tip).clicked() {
                self.run_action(Action::Pencil);
            }
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label("Cantos").on_hover_text("Raio dos cantos dos novos retângulos (0 = cantos retos). Para mudar um já desenhado, use o painel Costura → Medidas");
                    ui.add(len_drag(&mut self.corner_r, u).range(0.0..=200.0).speed(0.1));
                });
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("arc_kind").selected_text(self.arc_kind.label()).width(70.0).show_ui(ui, |ui| {
                        for k in ArcKind::ALL {
                            ui.selectable_value(&mut self.arc_kind, k, k.label());
                        }
                    })
                    .response
                    .on_hover_text("Arco: só a curva. Leque: fatia, fechada pelo centro. Corda: fechada por uma reta entre as pontas");
                    ui.add(egui::DragValue::new(&mut self.arc_start).range(-360.0..=360.0).speed(1.0).suffix("°")).on_hover_text("Ângulo inicial (0 = direita, 90 = embaixo)");
                    ui.label("a");
                    ui.add(egui::DragValue::new(&mut self.arc_end).range(-360.0..=360.0).speed(1.0).suffix("°")).on_hover_text("Ângulo final, no sentido do relógio");
                });
                ui.checkbox(&mut self.pencil_close, "Lápis: fechar a forma").on_hover_text("Ligado: o traço do lápis sempre vira uma forma fechada, com preenchimento");
            });
        });
        group(ui, "Editar ponto", |ui| {
            ui.vertical(|ui| {
                if small(ui, "✖ Excluir ponto").clicked() {
                    self.delete_node();
                }
                if small(ui, "~ Ponto suave").clicked() {
                    self.edit_node(|sp, i| {
                        let n = sp.nodes.len();
                        let prev = sp.nodes[(i + n - 1) % n].p;
                        let next = sp.nodes[(i + 1) % n].p;
                        let q = sp.nodes[i].p;
                        let d = (next - prev).norm();
                        sp.nodes[i].cin = q - d * (q.dist(prev) / 3.0);
                        sp.nodes[i].cout = q + d * (q.dist(next) / 3.0);
                    });
                }
                if small(ui, "◆ Ponto de canto").clicked() {
                    self.edit_node(|sp, i| {
                        let q = sp.nodes[i].p;
                        sp.nodes[i].cin = q;
                        sp.nodes[i].cout = q;
                    });
                }
            });
            ui.vertical(|ui| {
                if small(ui, "◯ Abrir/fechar caminho").clicked() {
                    self.edit_node(|sp, _| sp.closed = !sp.closed);
                }
                if small(ui, "↔ Inverter direção").clicked() {
                    self.edit_node(|sp, _| *sp = sp.reversed());
                }
                if small(ui, "✄ Dividir no ponto").on_hover_text("Contorno fechado: abre no ponto escolhido. Linha aberta: corta em duas linhas nesse ponto").clicked() {
                    self.split_at_point();
                }
                ui.label(RichText::new("Duplo clique na linha: novo ponto · Shift+clique ou arraste em volta: vários pontos").small());
            });
        });
        group(ui, "Costura", |ui| {
            let shapes = self.selected_shapes();
            let old = shapes.first().and_then(|i| shape_sew(&self.items, *i)).unwrap_or_else(|| self.defaults.clone());
            let mut new = old.clone();
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, c32(new.line_color));
                    egui::ComboBox::from_id_salt("rib_line").selected_text(new.line.label()).width(190.0).show_ui(ui, |ui| {
                        for k in LineKind::ALL {
                            ui.selectable_value(&mut new.line, k, k.label());
                        }
                    });
                });
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, c32(new.fill_color));
                    egui::ComboBox::from_id_salt("rib_fill").selected_text(new.fill.label()).width(190.0).show_ui(ui, |ui| {
                        for k in FillKind::ALL {
                            ui.selectable_value(&mut new.fill, k, k.label());
                        }
                    });
                });
            });
            if old.line != new.line || old.fill != new.fill {
                self.apply_sewing(&old, &new, true);
            }
        });
        group(ui, "Objetos", |ui| {
            if big(ui, "✂", "Separar", false).on_hover_text("Divide a forma em objetos independentes").clicked() {
                self.break_apart();
            }
            if big(ui, "🔗", "Combinar", false).on_hover_text("Guarda os objetos selecionados num só, sem mudar o desenho de cada um").clicked() {
                self.combine();
            }
            if big(ui, "⬤", "Unir", false).on_hover_text("Funde as formas fechadas selecionadas numa só área").clicked() {
                self.weld_sel();
            }
        });
        group(ui, "Converter", |ui| {
            if big(ui, "⋯", "Fixar pontos", false).on_hover_text("Transforma a forma em pontos fixos (não editáveis como vetor)").clicked() {
                self.convert_to_stitches();
            }
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let fill = self.theme().status;
        egui::Panel::bottom("status").frame(egui::Frame::NONE.fill(fill).inner_margin(egui::Margin::symmetric(8, 3))).show(ui, |ui| {
            ui.horizontal(|ui| {
                let st = stitch::stats(&self.runs);
                let (w, h) = if st.bbox.is_valid() { (st.bbox.w(), st.bbox.h()) } else { (0.0, 0.0) };
                let minutes = st.stitches as f64 / 600.0 + st.colors.saturating_sub(1) as f64 * 0.5;
                ui.label(format!("Pontos: {}", st.stitches));
                ui.separator();
                ui.label(format!("Cores: {}", st.colors));
                ui.separator();
                let u = self.units;
                ui.label(format!("Tamanho: {} × {}", u.num(w), u.fmt(h)));
                ui.separator();
                ui.label(if u == Units::Mm { format!("Bastidor: {} × {} mm", self.hoop.w, self.hoop.h) } else { format!("Bastidor: {} × {}", u.num(self.hoop.w), u.fmt(self.hoop.h)) });
                let hw = self.hoop.w / 2.0 + 0.01;
                let hh = self.hoop.h / 2.0 + 0.01;
                if st.bbox.is_valid() && (st.bbox.min.x < -hw || st.bbox.max.x > hw || st.bbox.min.y < -hh || st.bbox.max.y > hh) {
                    ui.colored_label(Color32::from_rgb(200, 30, 30), "⚠ fora do bastidor");
                }
                ui.separator();
                ui.label(format!("Tempo ≈ {:.0} min", minutes.ceil()));
                if let Some(link) = &self.agent {
                    ui.separator();
                    if link.clients() > 0 {
                        let last = if self.agent_last.is_empty() { String::new() } else { format!(" · último: {}", self.agent_last) };
                        ui.colored_label(Color32::from_rgb(40, 170, 70), format!("● Agente de IA conectado{last}")).on_hover_text("Desligue em Arquivo → Permitir agente de IA");
                    } else {
                        ui.colored_label(Color32::from_rgb(150, 150, 150), "○ Agente de IA permitido (aguardando)").on_hover_text("Conecte o agente pelo MCP (veja o README); desligue em Arquivo → Permitir agente de IA");
                    }
                }
                ui.separator();
                if let Some(c) = self.cursor_mm {
                    ui.label(format!("x {}  y {}", u.num(c.x), u.fmt(c.y)));
                    ui.separator();
                }
                ui.label(format!("Zoom {:.0}%", self.zoom / self.base_zoom() * 100.0));
                ui.separator();
                ui.label(&self.status);
            });
        });
    }

    fn simulator(&mut self, ui: &mut egui::Ui) {
        let fill = self.theme().sim;
        egui::Panel::bottom("sim").frame(egui::Frame::NONE.fill(fill).inner_margin(egui::Margin::symmetric(8, 4))).show(ui, |ui| {
            ui.horizontal(|ui| {
                let n = self.stream.len();
                ui.label(RichText::new("Simulador de pontos").strong());
                if ui.button("⏮").on_hover_text("Início").clicked() {
                    self.sim_pos = 0.0;
                    self.sim_playing = false;
                }
                let play = if self.sim_playing { "⏸" } else { "▶" };
                let tip = self.tip_with_key("Reproduzir a costura", Action::Play);
                if ui.button(play).on_hover_text(tip).clicked() {
                    self.run_action(Action::Play);
                }
                if ui.button("⏭").on_hover_text("Fim").clicked() {
                    self.sim_pos = f64::MAX;
                    self.sim_playing = false;
                }
                let mut pos = self.sim_pos.min(n as f64) as usize;
                ui.spacing_mut().slider_width = (ui.available_width() - 230.0).max(100.0);
                if ui.add(egui::Slider::new(&mut pos, 0..=n.max(1)).show_value(false)).changed() {
                    self.sim_pos = if pos >= n { f64::MAX } else { pos as f64 };
                }
                ui.label(format!("{pos}/{n}"));
                ui.spacing_mut().slider_width = 70.0;
                ui.label("Vel.");
                ui.add(egui::Slider::new(&mut self.sim_speed, 50.0..=5000.0).logarithmic(true).show_value(false)).on_hover_text("Velocidade");
            });
        });
    }

    // ------------------------------------------------------------ shape library

    fn lib_thumb(&mut self, ctx: &egui::Context, i: usize) -> Option<egui::TextureHandle> {
        if let Some(t) = self.lib_thumbs.get(&i) {
            return Some(t.clone());
        }
        let e = self.lib.as_ref()?.entries.get(i)?;
        let rgba = shapelib::thumbnail(&e.items, LIB_THUMB_PX);
        let img = egui::ColorImage::from_rgba_unmultiplied([LIB_THUMB_PX, LIB_THUMB_PX], &rgba);
        let t = ctx.load_texture(format!("forma-{i}"), img, egui::TextureOptions::LINEAR);
        self.lib_thumbs.insert(i, t.clone());
        Some(t)
    }

    fn reload_library(&mut self) {
        self.lib = Some(shapelib::Library::load());
        self.lib_thumbs.clear();
        self.lib_drag = None;
        if let Some(c) = &self.lib_cat {
            if !self.lib.as_ref().is_some_and(|l| l.categories().iter().any(|x| &x.0 == c)) {
                self.lib_cat = None;
            }
        }
    }

    /// Put library shape `i` with its middle at `at` (mm).
    fn add_from_library(&mut self, i: usize, at: P) {
        let Some(e) = self.lib.as_ref().and_then(|l| l.entries.get(i)) else { return };
        let label = e.label.clone();
        let mut new = e.place(at, self.lib_size, None);
        if new.len() > 1 {
            let g = shapelib::next_group(&self.items);
            for it in &mut new {
                it.group = Some(g);
            }
        }
        let n = new.len();
        self.add_items(new, false);
        self.status = if n > 1 { format!("\"{label}\": {n} peças, agrupadas") } else { format!("\"{label}\" posta na tela") };
    }

    fn shapes_panel(&mut self, ui: &mut egui::Ui) {
        let u = self.units;
        if self.lib.is_none() {
            self.reload_library();
        }
        ui.add(egui::TextEdit::singleline(&mut self.lib_query).hint_text("Buscar forma…").desired_width(f32::INFINITY)).on_hover_text("Procura pelo nome; acentos e maiúsculas não importam");
        let cats = self.lib.as_ref().map(|l| l.categories()).unwrap_or_default();
        let shown = self.lib_cat.as_ref().and_then(|c| cats.iter().find(|x| &x.0 == c)).map(|x| x.1.clone()).unwrap_or_else(|| "Todas as categorias".into());
        egui::ComboBox::from_id_salt("lib_cat").selected_text(shown).width(ui.available_width() - 8.0).show_ui(ui, |ui| {
            ui.selectable_value(&mut self.lib_cat, None, "Todas as categorias");
            for (k, l) in &cats {
                ui.selectable_value(&mut self.lib_cat, Some(k.clone()), l);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Tamanho");
            ui.add(len_drag(&mut self.lib_size, u).range(5.0..=300.0).speed(0.5)).on_hover_text("Lado maior da forma ao pô-la na tela; depois dá para mudar como qualquer objeto");
        });
        ui.separator();
        let found = self.lib.as_ref().map(|l| l.search(self.lib_cat.as_deref(), &self.lib_query)).unwrap_or_default();
        let ctx = ui.ctx().clone();
        let mut add: Option<usize> = None;
        let foot = 64.0;
        egui::ScrollArea::vertical().max_height((ui.available_height() - foot).max(80.0)).auto_shrink([false, false]).show(ui, |ui| {
            if found.is_empty() {
                ui.label(RichText::new("Nenhuma forma com esse nome.").weak());
            }
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            ui.horizontal_wrapped(|ui| {
                for &i in &found {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(52.0, 52.0), Sense::click_and_drag());
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let hot = resp.hovered() || self.lib_drag == Some(i);
                    ui.painter().rect_filled(rect, 4.0, if hot { Color32::from_rgb(225, 236, 252) } else { Color32::WHITE });
                    ui.painter().rect_stroke(rect, 4.0, Stroke::new(1.0, if hot { Color32::from_rgb(60, 110, 220) } else { Color32::from_gray(205) }), StrokeKind::Inside);
                    if let Some(t) = self.lib_thumb(&ctx, i) {
                        ui.painter().image(t.id(), rect.shrink(4.0), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                    }
                    let label = self.lib.as_ref().map(|l| l.entries[i].label.clone()).unwrap_or_default();
                    let resp = resp.on_hover_text(format!("{label}\nClique para pôr no meio da tela, ou arraste até o lugar."));
                    if resp.drag_started() {
                        self.lib_drag = Some(i);
                    }
                    if resp.clicked() {
                        add = Some(i);
                    }
                }
            });
        });
        if let Some(i) = add {
            let at = self.canvas_rect.map(|r| self.s2w(r, r.center())).unwrap_or(p(0.0, 0.0));
            self.add_from_library(i, at);
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Abrir a pasta").on_hover_text("Seus próprios SVGs: coloque-os nesta pasta (subpastas viram categorias) e clique em Atualizar").clicked() {
                if let Some(d) = shapelib::user_dir() {
                    match std::fs::create_dir_all(&d) {
                        Ok(()) => match std::process::Command::new("xdg-open").arg(&d).spawn() {
                            Ok(_) => self.status = format!("Pasta das suas formas: {}", d.display()),
                            Err(_) => self.status = format!("Coloque seus SVGs em {}", d.display()),
                        },
                        Err(e) => self.status = format!("Não deu para criar {}: {e}", d.display()),
                    }
                }
            }
            if ui.button("Atualizar").on_hover_text("Lê de novo a pasta das suas formas").clicked() {
                self.reload_library();
                let n = self.lib.as_ref().map_or(0, |l| l.entries.iter().filter(|e| e.file.is_some()).count());
                self.status = format!("Biblioteca atualizada: {n} forma(s) suas");
            }
        });
        if let Some(lib) = &self.lib {
            let mine = lib.entries.iter().filter(|e| e.file.is_some()).count();
            let mut txt = format!("{} formas · {} suas", lib.entries.len(), mine);
            if !lib.problems.is_empty() {
                txt.push_str(&format!(" · {} com problema", lib.problems.len()));
            }
            let r = ui.label(RichText::new(txt).small().weak());
            if !lib.problems.is_empty() {
                r.on_hover_text(lib.problems.join("\n"));
            }
        }
    }

    /// While a library shape is dragged: its outline under the pointer on the
    /// canvas, and on release over the canvas, the shape itself.
    fn library_drop(&mut self, ctx: &egui::Context, painter: &egui::Painter, rect: Rect) {
        let Some(i) = self.lib_drag else { return };
        let pos = ctx.pointer_latest_pos();
        let over = pos.filter(|q| rect.contains(*q) && !self.panel_covers(*q));
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        if let (Some(q), Some(e)) = (over, self.lib.as_ref().and_then(|l| l.entries.get(i))) {
            let at = self.s2w(rect, q);
            for it in e.place(at, self.lib_size, None) {
                if let Body::Shape(sh) = &it.body {
                    for sp in &sh.paths {
                        let mut pts: Vec<Pos2> = sp.flatten().into_iter().map(|w| self.w2s(rect, w)).collect();
                        if sp.closed && !pts.is_empty() {
                            pts.push(pts[0]);
                        }
                        painter.add(egui::Shape::dashed_line(&pts, Stroke::new(1.5, Color32::from_rgb(240, 130, 20)), 5.0, 3.0));
                    }
                }
            }
        } else if let (Some(q), Some(t)) = (pos, self.lib_thumbs.get(&i)) {
            // a little picture follows the pointer until it reaches the canvas
            let r = Rect::from_center_size(q + egui::vec2(18.0, 18.0), egui::vec2(36.0, 36.0));
            ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("lib_ghost"))).image(t.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::from_white_alpha(200));
        }
        if ctx.input(|x| x.pointer.any_released() || !x.pointer.any_down()) {
            self.lib_drag = None;
            if let Some(q) = over {
                let at = self.s2w(rect, q);
                self.add_from_library(i, at);
            }
        }
    }

    // ------------------------------------------------------------ start & recovery windows

    fn recovery_rows(&mut self, ui: &mut egui::Ui) {
        let now = unix_now();
        let mut recover_idx: Option<usize> = None;
        let mut discard_idx: Option<usize> = None;
        let list = self.recoveries.clone();
        for (idx, f) in list.iter().enumerate() {
            let name = if f.copy.nome.is_empty() { "Sem título" } else { f.copy.nome.as_str() };
            let ago = autosave::ago(now, f.copy.salvo_em);
            let n = f.copy.projeto.items.len();
            let objs = if n == 1 { "1 objeto".to_string() } else { format!("{n} objetos") };
            let confirming = self.discard_confirm.as_ref() == Some(&f.path);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(name).strong());
                    ui.label(RichText::new(format!("{ago} · {objs}")).small().weak());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if confirming {
                        if ui.button("Cancelar").clicked() {
                            self.discard_confirm = None;
                        }
                        let btn = egui::Button::new(RichText::new("Descartar de vez?").color(Color32::WHITE))
                            .fill(Color32::from_rgb(190, 50, 50));
                        if ui.add(btn).clicked() {
                            discard_idx = Some(idx);
                        }
                    } else {
                        if ui.button("Descartar").clicked() {
                            self.discard_confirm = Some(f.path.clone());
                        }
                        if ui.button("Recuperar").clicked() {
                            recover_idx = Some(idx);
                        }
                    }
                });
            });
            if idx + 1 < list.len() {
                ui.separator();
            }
        }
        if let Some(idx) = recover_idx {
            if let Some(found) = self.recoveries.get(idx).cloned() {
                if let Some(dir) = autosave::dir() {
                    let _ = self.recover_from(&dir, found);
                }
            }
        } else if let Some(idx) = discard_idx {
            if idx < self.recoveries.len() {
                let found = self.recoveries.remove(idx);
                autosave::discard(&found);
                self.discard_confirm = None;
                if self.recoveries.is_empty() {
                    self.recovery_open = false;
                }
            }
        }
    }

    fn welcome_window(&mut self, ctx: &egui::Context) {
        if !self.welcome_open {
            return;
        }
        enum Act {
            None,
            Blank,
            FromImage,
            OpenFile,
            Sample,
            OpenRecent(PathBuf),
            RemoveRecent(PathBuf),
        }
        let mut act = Act::None;
        let mut open = true;
        egui::Window::new("Bem-vindo")
            .open(&mut open)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .min_width(560.0)
            .max_width(560.0)
            .show(ctx, |ui| {
                ui.set_width(544.0);
                if !self.recoveries.is_empty() {
                    egui::Frame::group(ui.style()).inner_margin(8).show(ui, |ui| {
                        ui.label(RichText::new("Recuperar desenho").strong());
                        ui.label(RichText::new("Encontramos cópias de recuperação de uma sessão anterior:").small().weak());
                        ui.add_space(4.0);
                        self.recovery_rows(ui);
                    });
                    ui.add_space(8.0);
                }

                ui.horizontal(|ui| {
                    ui.label("Bastidor:");
                    let cur = HOOPS
                        .iter()
                        .find(|h| h.1 == self.welcome_hoop.w && h.2 == self.welcome_hoop.h)
                        .map(|h| h.0.to_string())
                        .unwrap_or_else(|| format!("{} × {} mm", self.welcome_hoop.w, self.welcome_hoop.h));
                    let hoops = hoops_for(&self.maquina);
                    egui::ComboBox::from_id_salt("welcome_hoop").selected_text(cur).width(160.0).show_ui(ui, |ui| {
                        for h in hoops {
                            if ui.selectable_label(self.welcome_hoop.w == h.1 && self.welcome_hoop.h == h.2, h.0).clicked() {
                                self.welcome_hoop = Hoop { w: h.1, h: h.2 };
                            }
                        }
                    });
                    ui.label(RichText::new("(para o desenho em branco)").small().weak());
                });
                if !hoop_fits(maquina(&self.maquina), self.welcome_hoop.w, self.welcome_hoop.h) {
                    ui.label(RichText::new("Este bastidor é maior que a máquina escolhida.").small().color(Color32::from_rgb(220, 140, 40)));
                }
                ui.add_space(6.0);

                egui::Grid::new("welcome_actions").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    let sz = egui::vec2(266.0, 32.0);
                    if ui.add(egui::Button::new("🗋 Desenho em branco").min_size(sz)).clicked() {
                        act = Act::Blank;
                    }
                    if ui
                        .add(egui::Button::new("🖼 Começar de uma imagem").min_size(sz))
                        .on_hover_text("Escolha uma imagem PNG ou JPG para transformar em pontos de bordado")
                        .clicked()
                    {
                        act = Act::FromImage;
                    }
                    ui.end_row();
                    if ui.add(egui::Button::new("📂 Abrir arquivo…").min_size(sz)).clicked() {
                        act = Act::OpenFile;
                    }
                    if ui.add(egui::Button::new("Ver o exemplo").min_size(sz)).clicked() {
                        act = Act::Sample;
                    }
                    ui.end_row();
                });
                ui.add_space(2.0);
                ui.label(RichText::new("Começar de uma imagem abre um arquivo PNG ou JPG para transformar a figura em pontos de bordado.").small().weak());

                ui.add_space(8.0);
                ui.separator();
                ui.label(RichText::new("Abertos recentemente").strong());
                ui.add_space(2.0);
                if self.recent.is_empty() {
                    ui.label(RichText::new("Nenhum arquivo recente.").small().weak());
                } else {
                    for p in self.recent.iter().take(MAX_WELCOME_RECENT).cloned() {
                        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string());
                        let folder = short_folder(&p);
                        let exists = p.exists();
                        ui.horizontal(|ui| {
                            if exists {
                                if ui
                                    .add(egui::Button::new(RichText::new(&name).strong()).frame(false))
                                    .on_hover_text(p.display().to_string())
                                    .clicked()
                                {
                                    act = Act::OpenRecent(p.clone());
                                }
                                ui.label(RichText::new(&folder).small().weak());
                            } else {
                                ui.label(RichText::new(&name).weak());
                                ui.label(RichText::new(format!("{folder} (não encontrado)")).small().weak());
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.small_button("✕").on_hover_text("Tirar da lista").clicked() {
                                        act = Act::RemoveRecent(p.clone());
                                    }
                                });
                            }
                        });
                    }
                }

                ui.add_space(8.0);
                ui.separator();
                if ui.checkbox(&mut self.show_welcome, "Mostrar esta janela ao abrir").changed() {
                    save_setting("inicio", self.show_welcome);
                }
            });
        if !open {
            self.welcome_open = false;
        }
        match act {
            Act::None => {}
            Act::Blank => {
                self.new_doc();
                if self.hoop != self.welcome_hoop {
                    self.hoop = self.welcome_hoop;
                    self.fit_pending = true;
                }
                self.edits_saved = self.edits;
                self.edits_copied = self.edits;
                self.welcome_open = false;
            }
            Act::FromImage => {
                self.welcome_open = false;
                self.status = "Escolha uma imagem (PNG ou JPG) para transformar em pontos de bordado".into();
                self.files.show_for(Purpose::Import, "");
                self.from_start = true;
            }
            Act::OpenFile => {
                self.welcome_open = false;
                self.files.show_for(Purpose::Import, "");
                self.from_start = true;
            }
            Act::Sample => {
                self.welcome_open = false;
            }
            Act::OpenRecent(path) => {
                self.welcome_open = false;
                self.open_from_start(path);
            }
            Act::RemoveRecent(path) => {
                self.remove_recent(&path);
            }
        }
    }

    fn recovery_window(&mut self, ctx: &egui::Context) {
        if !self.recovery_open || self.recoveries.is_empty() {
            self.recovery_open = false;
            return;
        }
        let mut open = true;
        egui::Window::new("Recuperar desenho")
            .open(&mut open)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .min_width(460.0)
            .max_width(540.0)
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(RichText::new("Encontramos cópias de recuperação de uma sessão anterior:").small().weak());
                ui.add_space(6.0);
                self.recovery_rows(ui);
            });
        if !open {
            self.recovery_open = false;
            self.discard_confirm = None;
        }
    }

    // ------------------------------------------------------------ side panels (dock, float, auto-hide)

    fn panel_state(&self, which: WhichPanel) -> PanelState {
        match which {
            WhichPanel::Order => self.panels.order,
            WhichPanel::Side => self.panels.side,
        }
    }

    fn set_panel_state(&mut self, which: WhichPanel, st: PanelState) {
        let st = PanelState { auto_hide: st.auto_hide && st.dock != Dock::Floating, ..st };
        let slot = match which {
            WhichPanel::Order => &mut self.panels.order,
            WhichPanel::Side => &mut self.panels.side,
        };
        if *slot != st {
            *slot = st;
            self.panel_rt_mut(which).reset_transient();
            save_setting("paineis", self.panels.to_json());
        }
    }

    fn panel_rt(&self, which: WhichPanel) -> &PanelRuntime {
        match which {
            WhichPanel::Order => &self.order_rt,
            WhichPanel::Side => &self.side_rt,
        }
    }

    fn panel_rt_mut(&mut self, which: WhichPanel) -> &mut PanelRuntime {
        match which {
            WhichPanel::Order => &mut self.order_rt,
            WhichPanel::Side => &mut self.side_rt,
        }
    }

    /// Ensure a panel is visible (and popped open if auto-hidden) when a tool switches to it.
    fn reveal_panel(&mut self, which: WhichPanel) {
        let mut st = self.panel_state(which);
        if !st.shown {
            st.shown = true;
            self.set_panel_state(which, st);
        }
        if st.auto_hide && st.dock != Dock::Floating {
            let rt = self.panel_rt_mut(which);
            rt.peek = true;
            rt.left_at = None;
        }
    }

    /// Whether a screen point lies over a floating panel window or an auto-hide overlay.
    fn panel_covers(&self, pos: Pos2) -> bool {
        [&self.order_rt, &self.side_rt]
            .into_iter()
            .any(|rt| rt.overlay_rect.is_some_and(|r| r.contains(pos)) || rt.float_rect.is_some_and(|r| r.contains(pos)))
    }

    fn panel_contents(&mut self, which: WhichPanel, ui: &mut egui::Ui) {
        match which {
            WhichPanel::Order => self.order_contents(ui),
            WhichPanel::Side => self.side_contents(ui),
        }
    }

    fn panel_menu(&mut self, ui: &mut egui::Ui, which: WhichPanel) {
        let cur = self.panel_state(which);
        let mut next = cur;
        ui.menu_button(PANEL_MENU, |ui| {
            if ui.selectable_label(next.dock == Dock::Left, "Encaixar à esquerda").clicked() {
                next.dock = Dock::Left;
                ui.close();
            }
            if ui.selectable_label(next.dock == Dock::Right, "Encaixar à direita").clicked() {
                next.dock = Dock::Right;
                ui.close();
            }
            if ui.selectable_label(next.dock == Dock::Floating, "Soltar numa janela").clicked() {
                next.dock = Dock::Floating;
                next.auto_hide = false;
                ui.close();
            }
            if next.dock != Dock::Floating {
                ui.separator();
                ui.checkbox(&mut next.auto_hide, "Esconder sozinho");
            }
            ui.separator();
            if ui.button("Fechar painel").clicked() {
                next.shown = false;
                ui.close();
            }
        });
        if next != cur {
            self.set_panel_state(which, next);
        }
    }

    fn draw_docked_panels(&mut self, ui: &mut egui::Ui) {
        self.draw_docked_panel(ui, WhichPanel::Order);
        self.draw_docked_panel(ui, WhichPanel::Side);
    }

    fn draw_docked_panel(&mut self, ui: &mut egui::Ui, which: WhichPanel) {
        let st = self.panel_state(which);
        if !st.shown || st.dock == Dock::Floating {
            self.panel_rt_mut(which).strip_rect = None;
            return;
        }
        if !st.auto_hide {
            self.panel_rt_mut(which).strip_rect = None;
            self.panel_rt_mut(which).overlay_rect = None;
            let panel = match st.dock {
                Dock::Left => egui::Panel::left(which.panel_id()),
                Dock::Right => egui::Panel::right(which.panel_id()),
                Dock::Floating => return,
            };
            let resp = panel.resizable(true).default_size(which.default_width()).show(ui, |ui| {
                self.panel_contents(which, ui);
            });
            self.panel_rt_mut(which).width = resp.response.rect.width().max(140.0);
        } else {
            let strip = match st.dock {
                Dock::Left => egui::Panel::left(which.strip_id()),
                Dock::Right => egui::Panel::right(which.strip_id()),
                Dock::Floating => return,
            };
            let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(0);
            let resp = strip.resizable(false).exact_size(STRIP_W).frame(frame).show(ui, |ui| {
                let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click());
                let hot = resp.hovered() || self.panel_rt(which).peek;
                if hot {
                    ui.painter().rect_filled(rect, 0.0, ui.visuals().widgets.hovered.bg_fill);
                }
                let color = if hot { ui.visuals().strong_text_color() } else { ui.visuals().text_color() };
                let galley = ui.painter().layout_no_wrap(which.title().to_string(), FontId::proportional(12.5), color);
                let (gw, gh) = (galley.size().x, galley.size().y);
                let (pos, angle) = match st.dock {
                    Dock::Left => (
                        Pos2::new(rect.center().x - gh * 0.5, (rect.min.y + 12.0 + gw).min(rect.max.y - 4.0)),
                        -std::f32::consts::FRAC_PI_2,
                    ),
                    _ => (Pos2::new(rect.center().x + gh * 0.5, rect.min.y + 12.0), std::f32::consts::FRAC_PI_2),
                };
                ui.painter().add(egui::Shape::Text(egui::epaint::TextShape::new(pos, galley, color).with_angle(angle)));
                resp
            });
            let strip_rect = resp.response.rect;
            let strip_resp = resp.inner;
            let rt = self.panel_rt_mut(which);
            rt.strip_rect = Some(strip_rect);
            if strip_resp.hovered() || strip_resp.clicked() {
                rt.peek = true;
                rt.left_at = None;
            }
        }
    }

    fn draw_floating_and_overlays(&mut self, ctx: &egui::Context) {
        self.draw_floating_panel(ctx, WhichPanel::Order);
        self.draw_floating_panel(ctx, WhichPanel::Side);
        self.draw_panel_overlay(ctx, WhichPanel::Order);
        self.draw_panel_overlay(ctx, WhichPanel::Side);
    }

    fn draw_floating_panel(&mut self, ctx: &egui::Context, which: WhichPanel) {
        let st = self.panel_state(which);
        if !st.shown || st.dock != Dock::Floating {
            let rt = self.panel_rt_mut(which);
            rt.float_rect = None;
            rt.float_dragging = false;
            rt.float_drop = None;
            return;
        }
        let mut open = true;
        let screen = ctx.content_rect();
        let w = self.panel_rt(which).width.clamp(160.0, 420.0);
        let def_pos = match which {
            WhichPanel::Order => Pos2::new(40.0, 140.0),
            WhichPanel::Side => Pos2::new((screen.max.x - w - 40.0).max(40.0), 140.0),
        };
        let resp = egui::Window::new(which.title())
            .id(egui::Id::unique(which.float_id()))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_pos(def_pos)
            .default_size(egui::vec2(w, 480.0))
            .show(ctx, |ui| {
                self.panel_contents(which, ui);
            });
        if !open {
            let mut next = self.panel_state(which);
            next.shown = false;
            self.set_panel_state(which, next);
            return;
        }
        let st_now = self.panel_state(which);
        if !st_now.shown || st_now.dock != Dock::Floating {
            let rt = self.panel_rt_mut(which);
            rt.float_rect = None;
            rt.float_dragging = false;
            rt.float_drop = None;
            return;
        }
        if let Some(r) = resp.as_ref().map(|r| r.response.rect) {
            let rt = self.panel_rt_mut(which);
            rt.float_rect = Some(r);
            rt.width = r.width().clamp(160.0, 480.0);
        }
        let ptr = ctx.pointer_latest_pos();
        let edge = ptr.and_then(|q| {
            if q.x <= screen.min.x + STRIP_W {
                Some(Dock::Left)
            } else if q.x >= screen.max.x - STRIP_W {
                Some(Dock::Right)
            } else {
                None
            }
        });
        let dragging = resp.as_ref().is_some_and(|r| r.response.dragged()) && self.order_drag.is_none() && self.lib_drag.is_none();
        let stopped = resp.as_ref().is_some_and(|r| r.response.drag_stopped());
        if dragging {
            let rt = self.panel_rt_mut(which);
            rt.float_dragging = true;
            rt.float_drop = edge;
            if let Some(side) = edge {
                let stripe = match side {
                    Dock::Left => Rect::from_min_max(screen.min, Pos2::new(screen.min.x + STRIP_W, screen.max.y)),
                    Dock::Right => Rect::from_min_max(Pos2::new(screen.max.x - STRIP_W, screen.min.y), screen.max),
                    Dock::Floating => Rect::NOTHING,
                };
                let tag = match which {
                    WhichPanel::Order => "dock_stripe_order",
                    WhichPanel::Side => "dock_stripe_side",
                };
                let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique(tag)));
                p.rect_filled(stripe, 0.0, Color32::from_rgba_unmultiplied(30, 110, 240, 95));
                p.rect_stroke(stripe, 0.0, Stroke::new(2.0, Color32::from_rgb(30, 110, 240)), StrokeKind::Inside);
            }
        } else if self.panel_rt(which).float_dragging && (stopped || ctx.input(|i| !i.pointer.any_down())) {
            let target = edge.or(self.panel_rt(which).float_drop);
            let rt = self.panel_rt_mut(which);
            rt.float_dragging = false;
            rt.float_drop = None;
            if let Some(dock) = target {
                let mut next = self.panel_state(which);
                next.dock = dock;
                next.auto_hide = false;
                self.set_panel_state(which, next);
            }
        } else {
            let rt = self.panel_rt_mut(which);
            rt.float_dragging = false;
            rt.float_drop = None;
        }
    }

    fn draw_panel_overlay(&mut self, ctx: &egui::Context, which: WhichPanel) {
        let st = self.panel_state(which);
        if !st.shown || st.dock == Dock::Floating || !st.auto_hide || !self.panel_rt(which).peek {
            self.panel_rt_mut(which).overlay_rect = None;
            return;
        }
        let Some(strip_rect) = self.panel_rt(which).strip_rect else { return };
        let w = self.panel_rt(which).width.clamp(160.0, 480.0);
        let h = strip_rect.height().max(120.0);
        let pos = match st.dock {
            Dock::Left => Pos2::new(strip_rect.max.x, strip_rect.min.y),
            Dock::Right => Pos2::new((strip_rect.min.x - w).max(0.0), strip_rect.min.y),
            Dock::Floating => return,
        };
        let area = egui::Area::new(egui::Id::unique(which.overlay_id()))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .interactable(true)
            .show(ctx, |ui| {
                let frame = egui::Frame::window(ui.style());
                let pad = frame.inner_margin.sum();
                let inner_w = (w - pad.x).max(120.0);
                let inner_h = (h - pad.y).max(100.0);
                frame.show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_min_height(inner_h);
                    ui.set_max_height(inner_h);
                    ui.vertical(|ui| {
                        self.panel_contents(which, ui);
                    });
                });
            });
        let overlay_rect = area.response.rect;
        let st_now = self.panel_state(which);
        if !st_now.shown || st_now.dock == Dock::Floating || !st_now.auto_hide {
            let rt = self.panel_rt_mut(which);
            rt.peek = false;
            rt.left_at = None;
            rt.overlay_rect = None;
            return;
        }
        self.panel_rt_mut(which).overlay_rect = Some(overlay_rect);
        let ptr = ctx.pointer_latest_pos();
        let over = ptr.is_some_and(|q| strip_rect.contains(q) || overlay_rect.contains(q));
        let busy = ctx.input(|i| i.pointer.any_down())
            || self.order_drag.is_some()
            || self.lib_drag.is_some()
            || egui::Popup::is_any_open(ctx)
            || ctx.egui_wants_keyboard_input();
        if over || busy {
            self.panel_rt_mut(which).left_at = None;
        } else {
            let now = ctx.input(|i| i.time);
            let left = *self.panel_rt_mut(which).left_at.get_or_insert(now);
            let elapsed = now - left;
            if elapsed >= AUTO_HIDE_DELAY {
                let rt = self.panel_rt_mut(which);
                rt.peek = false;
                rt.left_at = None;
                rt.overlay_rect = None;
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64((AUTO_HIDE_DELAY - elapsed).max(0.02)));
            }
        }
    }

    fn order_contents(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.left_tab, LeftTab::Order, RichText::new("Ordem").strong()).on_hover_text("Ordem de costura: os objetos na ordem em que são bordados");
            ui.selectable_value(&mut self.left_tab, LeftTab::Shapes, RichText::new("Formas").strong()).on_hover_text("Biblioteca de formas prontas: clique ou arraste para a tela");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.panel_menu(ui, WhichPanel::Order);
            });
        });
        if self.left_tab == LeftTab::Shapes {
            self.order_drag = None;
            self.shapes_panel(ui);
            return;
        }
        ui.horizontal(|ui| {
            let tip = self.tip_with_key("Costurar antes", Action::SewEarlier);
            if ui.small_button("⬆").on_hover_text(tip).clicked() {
                self.run_action(Action::SewEarlier);
            }
            let tip = self.tip_with_key("Costurar depois", Action::SewLater);
            if ui.small_button("⬇").on_hover_text(tip).clicked() {
                self.run_action(Action::SewLater);
            }
            let tip = self.tip_with_key("Otimizar ordem (agrupar cores)", Action::GroupColors);
            if ui.small_button("🎨").on_hover_text(tip).clicked() {
                self.run_action(Action::GroupColors);
            }
            let tip = self.tip_with_key("Excluir", Action::Delete);
            if ui.small_button("🗑").on_hover_text(tip).clicked() {
                self.run_action(Action::Delete);
            }
        });
        ui.horizontal(|ui| {
            if ui.selectable_value(&mut self.order_by_color, false, "Objetos").clicked() {
                self.order_drag = None;
            }
            if ui.selectable_value(&mut self.order_by_color, true, "Por cor").clicked() {
                self.order_drag = None;
            }
        });
        ui.separator();
        if self.order_drag.is_some() && ui.ctx().input(|x| x.key_pressed(egui::Key::Escape)) {
            self.order_drag = None;
            self.status = "Movimento cancelado".into();
        }
        if self.order_by_color {
            if matches!(self.order_drag, Some(OrderDrag::Items)) {
                self.order_drag = None;
            }
            self.order_colors_list(ui);
        } else {
            if matches!(self.order_drag, Some(OrderDrag::Color(_))) {
                self.order_drag = None;
            }
            self.order_items_list(ui);
        }
    }

    /// Draw the 2 px drop line and auto-scroll the list near its top/bottom edge.
    /// None when the pointer is away from the list: dropping there cancels.
    fn order_drag_feedback(ui: &mut egui::Ui, rects: &[Rect], pos: Pos2) -> Option<usize> {
        let clip = ui.clip_rect();
        if !clip.expand2(egui::vec2(40.0, 60.0)).contains(pos) {
            return None;
        }
        let centers: Vec<f32> = rects.iter().map(|r| r.center().y).collect();
        let slot = drop_slot(&centers, pos.y);
        if !rects.is_empty() {
            let y = if slot == 0 {
                rects[0].min.y + 1.0
            } else if slot >= rects.len() {
                rects[rects.len() - 1].max.y - 1.0
            } else {
                (rects[slot - 1].max.y + rects[slot].min.y) * 0.5
            };
            let x0 = rects[0].min.x;
            let x1 = rects[0].max.x;
            ui.painter().line_segment([Pos2::new(x0, y), Pos2::new(x1, y)], Stroke::new(2.0, SEL_BLUE));
        }
        let margin = 28.0;
        let dt = ui.input(|x| x.stable_dt).min(0.05);
        let speed = 280.0;
        if pos.y < clip.min.y + margin {
            let k = ((clip.min.y + margin - pos.y) / margin).clamp(0.15, 2.0);
            ui.scroll_with_delta(egui::vec2(0.0, speed * k * dt));
            ui.ctx().request_repaint();
        } else if pos.y > clip.max.y - margin {
            let k = ((pos.y - (clip.max.y - margin)) / margin).clamp(0.15, 2.0);
            ui.scroll_with_delta(egui::vec2(0.0, -speed * k * dt));
            ui.ctx().request_repaint();
        }
        Some(slot)
    }

    /// Floating label by the pointer while dragging in the sewing order list.
    fn draw_drag_badge(ctx: &egui::Context, text: &str) {
        if let Some(pos) = ctx.pointer_latest_pos() {
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("order_drag")));
            let galley = p.layout_no_wrap(text.to_string(), FontId::proportional(12.0), Color32::WHITE);
            let at = pos + egui::vec2(14.0, 14.0);
            let r = Rect::from_min_size(at, galley.size()).expand(4.0);
            p.rect_filled(r, 4.0, SEL_BLUE);
            p.galley(at, galley, Color32::WHITE);
        }
    }

    fn order_items_list(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let row_sel = self.theme().row_sel;
        let mut clicked: Option<(usize, bool)> = None;
        let mut toggle: Option<usize> = None;
        let mut lock_click: Option<usize> = None;
        let mut drag_start: Option<usize> = None;
        let add_mod = ui.input(|x| x.modifiers.command || x.modifiers.shift);
        let dragging = self.order_drag == Some(OrderDrag::Items);
        let mut row_rects: Vec<Rect> = Vec::with_capacity(self.items.len());
        let drop_at = egui::ScrollArea::vertical()
            .id_salt("order_items_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, it) in self.items.iter().enumerate() {
                    let selected = self.sel.contains(&i);
                    let dim = dragging && selected;
                    let row = ui.scope_builder(egui::UiBuilder::new().id_salt(("order_row", i)).sense(Sense::drag()), |ui| {
                        if dim {
                            ui.multiply_opacity(0.4);
                        }
                        egui::Frame::NONE
                            .fill(if selected { row_sel } else { Color32::TRANSPARENT })
                            .inner_margin(3)
                            .corner_radius(3)
                            .show(ui, |ui| {
                                ui.set_min_width((ui.available_width() - 6.0).max(0.0));
                                ui.horizontal(|ui| {
                                    ui.add(egui::Label::new(RichText::new(format!("{}", i + 1)).small()).selectable(false));
                                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(44.0, 44.0), Sense::click());
                                    draw_thumb(ui.painter(), rect, it);
                                    if resp.clicked() {
                                        clicked = Some((i, add_mod));
                                    }
                                    ui.vertical(|ui| {
                                        let name: String = it.name.chars().take(18).collect();
                                        if ui.selectable_label(selected, RichText::new(name).size(12.0)).clicked() {
                                            clicked = Some((i, add_mod));
                                        }
                                        ui.horizontal(|ui| {
                                            let eye = if it.visible { "👁" } else { "—" };
                                            if ui.small_button(eye).on_hover_text("Mostrar/ocultar").clicked() {
                                                toggle = Some(i);
                                            }
                                            let lock = if it.locked { "🔒" } else { "🔓" };
                                            let tip = if it.locked { "Travado: não pode ser escolhido nem movido. Clique para destravar" } else { "Clique para travar (não poderá ser escolhido nem movido)" };
                                            if ui.small_button(RichText::new(lock).weak()).on_hover_text(tip).clicked() {
                                                lock_click = Some(i);
                                            }
                                            for c in it.colors().iter().take(5) {
                                                let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
                                                ui.painter().rect_filled(r, 2.0, c32(*c));
                                            }
                                        });
                                    });
                                });
                            });
                    });
                    row_rects.push(row.response.rect);
                    if row.response.drag_started_by(egui::PointerButton::Primary) {
                        drag_start = Some(i);
                    }
                }
                if dragging {
                    ctx.pointer_latest_pos().and_then(|pos| Self::order_drag_feedback(ui, &row_rects, pos))
                } else {
                    None
                }
            })
            .inner;
        #[cfg(test)]
        self.order_rects.clone_from(&row_rects);

        if let Some(i) = drag_start {
            if self.items[i].locked {
                self.status = "Esse objeto está travado: clique no cadeado para destravar".into();
            } else {
                if !self.sel.contains(&i) {
                    self.sel = vec![i];
                    self.node_sel = None;
                    self.run_pick = 0;
                }
                self.order_drag = Some(OrderDrag::Items);
            }
            clicked = None;
        }
        if self.order_drag == Some(OrderDrag::Items) {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            let n = self.sel.len().max(1);
            let label = if n == 1 { "Mover 1 objeto".to_string() } else { format!("Mover {n} objetos") };
            Self::draw_drag_badge(&ctx, &label);
            if drag_start.is_none() && ctx.input(|x| x.pointer.any_released() || !x.pointer.any_down()) {
                self.order_drag = None;
                if let Some(slot) = drop_at {
                    let sel = self.sorted_sel();
                    if !sel.is_empty() {
                        let dst = slot - sel.iter().filter(|&&i| i < slot).count();
                        let same = sel.iter().copied().eq(dst..dst + sel.len());
                        if !same {
                            self.checkpoint();
                            let new_sel = ops::move_to(&mut self.items, &sel, slot);
                            let count = new_sel.len();
                            let at = new_sel.first().map(|i| i + 1).unwrap_or(1);
                            self.sel = new_sel;
                            self.node_sel = None;
                            self.changed();
                            self.status = format!("{count} objeto(s) agora em {at} na ordem de costura");
                        }
                    }
                }
            }
        }
        if let Some(i) = lock_click {
            let on = !self.items[i].locked;
            self.set_lock(vec![i], on);
            clicked = None;
        }
        if let Some((i, _)) = clicked {
            if self.items[i].locked {
                self.status = "Esse objeto está travado: clique no cadeado para destravar".into();
                clicked = None;
            }
        }
        if let Some((i, add)) = clicked {
            if add {
                if let Some(pos) = self.sel.iter().position(|x| *x == i) {
                    self.sel.remove(pos);
                } else {
                    self.sel.push(i);
                }
            } else {
                self.sel = vec![i];
            }
            self.node_sel = None;
            self.run_pick = 0;
        }
        if let Some(i) = toggle {
            self.checkpoint();
            self.items[i].visible = !self.items[i].visible;
            self.changed();
        }
    }

    fn order_colors_list(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Arraste uma cor para mudar a ordem; dentro de cada cor a ordem é mantida.").small().weak());
        let colors = ops::color_order(&self.items);
        let ctx = ui.ctx().clone();
        let row_sel = self.theme().row_sel;
        let dragging = match self.order_drag {
            Some(OrderDrag::Color(c)) => Some(c),
            _ => None,
        };
        let mut color_click: Option<u8> = None;
        let mut drag_start: Option<u8> = None;
        let mut row_rects: Vec<Rect> = Vec::with_capacity(colors.len());
        let drop_at = egui::ScrollArea::vertical()
            .id_salt("order_colors_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if colors.is_empty() {
                    ui.label(RichText::new("Nenhuma cor no desenho.").small().weak());
                }
                for &c in &colors {
                    let count = self.items.iter().filter(|it| it.colors().first() == Some(&c)).count();
                    let selected = self.sel.iter().any(|&i| self.items.get(i).and_then(|it| it.colors().first().copied()) == Some(c));
                    let dim = dragging == Some(c);
                    let row = ui.scope_builder(egui::UiBuilder::new().id_salt(("order_color_row", c)).sense(Sense::click_and_drag()), |ui| {
                        if dim {
                            ui.multiply_opacity(0.4);
                        }
                        egui::Frame::NONE
                            .fill(if selected { row_sel } else { Color32::TRANSPARENT })
                            .inner_margin(4)
                            .corner_radius(3)
                            .show(ui, |ui| {
                                ui.set_min_width((ui.available_width() - 8.0).max(0.0));
                                ui.horizontal(|ui| {
                                    let (r, _) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), Sense::hover());
                                    ui.painter().rect_filled(r, 3.0, c32(c));
                                    ui.painter().rect_stroke(r, 3.0, Stroke::new(1.0, Color32::from_gray(130)), StrokeKind::Inside);
                                    ui.vertical(|ui| {
                                        ui.add(egui::Label::new(RichText::new(threads::label(c)).size(12.0)).selectable(false));
                                        let lbl = if count == 1 { "1 objeto".to_string() } else { format!("{count} objetos") };
                                        ui.add(egui::Label::new(RichText::new(lbl).small().weak()).selectable(false));
                                    });
                                });
                            });
                    });
                    row_rects.push(row.response.rect);
                    if row.response.drag_started_by(egui::PointerButton::Primary) {
                        drag_start = Some(c);
                    } else if row.response.clicked() {
                        color_click = Some(c);
                    }
                }
                if dragging.is_some() {
                    ctx.pointer_latest_pos().and_then(|pos| Self::order_drag_feedback(ui, &row_rects, pos))
                } else {
                    None
                }
            })
            .inner;
        #[cfg(test)]
        self.order_rects.clone_from(&row_rects);

        if let Some(c) = drag_start {
            self.order_drag = Some(OrderDrag::Color(c));
            color_click = None;
        }
        if let Some(c) = color_click {
            let picked: Vec<usize> = (0..self.items.len())
                .filter(|&i| !self.items[i].locked && self.items[i].colors().first() == Some(&c))
                .collect();
            self.sel = picked;
            self.node_sel = None;
            self.run_pick = 0;
            if self.sel.is_empty() {
                self.status = "Todos os objetos dessa cor estão travados".into();
            }
        }
        if let Some(OrderDrag::Color(drag_c)) = self.order_drag {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            Self::draw_drag_badge(&ctx, &threads::name(drag_c));
            if drag_start.is_none() && ctx.input(|x| x.pointer.any_released() || !x.pointer.any_down()) {
                self.order_drag = None;
                if let Some(slot) = drop_at {
                    if let Some(from) = colors.iter().position(|&x| x == drag_c) {
                        let mut new_order = colors.clone();
                        new_order.remove(from);
                        let dst = if slot > from { slot - 1 } else { slot }.min(new_order.len());
                        new_order.insert(dst, drag_c);
                        if new_order != colors {
                            self.apply_color_order(&new_order);
                        }
                    }
                }
            }
        }
    }

    fn side_contents(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.side, Side::Color, "🎨 Cor");
            ui.selectable_value(&mut self.side, Side::Sewing, "🖊 Costura");
            ui.selectable_value(&mut self.side, Side::Text, "A Texto");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.panel_menu(ui, WhichPanel::Side);
            });
        });
        ui.separator();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.side {
            Side::Color => self.color_pane(ui),
            Side::Sewing => self.sewing_pane(ui),
            Side::Text => self.text_pane(ui),
        });
    }

    fn color_pane(&mut self, ui: &mut egui::Ui) {
        let stitch_sel: Option<usize> = self.sel.iter().copied().find(|i| matches!(self.items.get(*i).map(|x| &x.body), Some(Body::Stitches(_))));
        let shapes = self.selected_shapes();
        let cur = if let Some(si) = stitch_sel {
            let mut cur = 20;
            if let Body::Stitches(runs) = &self.items[si].body {
                ui.label("Cores do bordado (escolha uma para trocar):");
                ui.horizontal_wrapped(|ui| {
                    for (k, r) in runs.iter().enumerate() {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), Sense::click());
                        ui.painter().rect_filled(rect, 3.0, c32(r.color));
                        if k == self.run_pick {
                            ui.painter().rect_stroke(rect, 3.0, Stroke::new(2.0, SEL_BLUE), StrokeKind::Outside);
                        }
                        if resp.clicked() {
                            self.run_pick = k;
                        }
                    }
                });
                cur = runs.get(self.run_pick).map(|r| r.color).unwrap_or(20);
            }
            cur
        } else {
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.target, Target::Line, "Linha");
                ui.radio_value(&mut self.target, Target::Region, "Região");
            });
            let sew = shapes.first().and_then(|i| shape_sew(&self.items, *i)).unwrap_or_else(|| self.defaults.clone());
            if self.target == Target::Line {
                sew.line_color
            } else {
                sew.fill_color
            }
        };
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(28.0, 36.0), Sense::hover());
            ui.painter().rect_filled(r, 4.0, c32(cur));
            ui.vertical(|ui| {
                let l = threads::linha(cur);
                ui.label(RichText::new(threads::code(cur)).strong());
                ui.label(l.nome.as_str());
                ui.label(RichText::new(l.cartela.as_str()).small().weak());
            });
        });
        ui.separator();
        #[cfg(test)]
        let pick_res = draw_chart_picker(ui, "palette", cur, Some(&mut self.palette_rects));
        #[cfg(not(test))]
        let pick_res = draw_chart_picker(ui, "palette", cur, None);
        if let Some(res) = pick_res {
            match res {
                Ok(c) => {
                    if let Some(si) = stitch_sel {
                        self.checkpoint();
                        if let Body::Stitches(runs) = &mut self.items[si].body {
                            if let Some(r) = runs.get_mut(self.run_pick) {
                                r.color = c;
                            }
                        }
                        self.items[si].touch();
                        self.changed();
                    } else {
                        let old = shapes.first().and_then(|i| shape_sew(&self.items, *i)).unwrap_or_else(|| self.defaults.clone());
                        let mut new = old.clone();
                        if self.target == Target::Line {
                            new.line_color = c;
                            if new.line == LineKind::None && !shapes.is_empty() {
                                new.line = LineKind::Running;
                            }
                        } else {
                            new.fill_color = c;
                        }
                        self.apply_sewing(&old, &new, true);
                    }
                }
                Err(e) => self.status = e,
            }
        }
    }

    fn sewing_pane(&mut self, ui: &mut egui::Ui) {
        let mut simple = self.simple_sewing;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut simple, true, "Iniciante")
                .on_hover_text("Mostra só os ajustes principais (cor, tipo de ponto e densidade); os outros continuam como estão");
            ui.selectable_value(&mut simple, false, "Especialista")
                .on_hover_text("Mostra todos os ajustes de costura, direção, base, compensação e medidas");
        });
        if simple != self.simple_sewing {
            self.simple_sewing = simple;
            save_setting("modo_costura", if simple { "iniciante" } else { "especialista" });
        }
        ui.separator();
        let u = self.units;
        let shapes = self.selected_shapes();
        if shapes.is_empty() {
            if self.sel.is_empty() {
                ui.label(RichText::new("Nada selecionado: estes valores valem para as próximas formas.").italics());
            } else {
                ui.label("Bordado importado: use a aba Cor para trocar cores, ou mova, gire e redimensione no desenho.");
            }
        } else {
            ui.label(format!("{} forma(s) selecionada(s)", shapes.len()));
        }
        if shapes.is_empty() && !self.sel.is_empty() {
            self.geometry_editor(ui);
            return;
        }
        let old = shapes.first().and_then(|i| shape_sew(&self.items, *i)).unwrap_or_else(|| self.defaults.clone());
        let mut s = old.clone();
        self.guide_hover = None;
        if self.simple_sewing {
            let mut go_color: Option<Target> = None;
            let color_row = |ui: &mut egui::Ui, label: &str, col: u8| -> bool {
                ui.horizontal(|ui| {
                    ui.label(label);
                    let (r, resp) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), Sense::click());
                    ui.painter().rect_filled(r, 3.0, c32(col));
                    ui.painter().rect_stroke(r, 3.0, Stroke::new(1.0, Color32::from_gray(130)), StrokeKind::Inside);
                    let text = threads::label(col);
                    let btn = ui.add(egui::Button::new(text).frame(false)).on_hover_text("Clique para trocar a cor");
                    resp.on_hover_text("Clique para trocar a cor").clicked() || btn.clicked()
                })
                .inner
            };
            ui.add_space(4.0);
            ui.label(RichText::new("Costura da linha").strong());
            if color_row(ui, "Cor:", s.line_color) {
                go_color = Some(Target::Line);
            }
            egui::ComboBox::from_id_salt("line_kind").selected_text(s.line.label()).width(220.0).show_ui(ui, |ui| {
                for k in LineKind::ALL {
                    ui.selectable_value(&mut s.line, k, k.label());
                }
            });
            if s.line == LineKind::Satin {
                egui::Grid::new("line_grid_simple").num_columns(2).show(ui, |ui| {
                    ui.label("Densidade");
                    ui.add(egui::DragValue::new(&mut s.satin_density).range(1.0..=10.0).speed(0.05).suffix(" linhas/mm"));
                    ui.end_row();
                });
            }
            ui.separator();
            ui.label(RichText::new("Costura da região").strong());
            if color_row(ui, "Cor:", s.fill_color) {
                go_color = Some(Target::Region);
            }
            egui::ComboBox::from_id_salt("fill_kind").selected_text(s.fill.label()).width(220.0).show_ui(ui, |ui| {
                for k in FillKind::ALL {
                    ui.selectable_value(&mut s.fill, k, k.label());
                }
            });
            if s.fill != FillKind::None {
                egui::Grid::new("fill_grid_simple").num_columns(2).show(ui, |ui| {
                    ui.label("Densidade");
                    ui.add(egui::DragValue::new(&mut s.fill_density).range(1.0..=10.0).speed(0.05).suffix(" linhas/mm"));
                    ui.end_row();
                });
            }
            ui.add_space(6.0);
            ui.label(RichText::new("Os outros ajustes continuam como estão. Mude para Especialista para ver todos.").small().weak());
            let pointer_down = ui.input(|i| i.pointer.any_down());
            if !same_sew(&old, &s) {
                let step = !self.attr_edit;
                self.apply_sewing(&old, &s, step);
                self.attr_edit = pointer_down;
            } else if !pointer_down {
                self.attr_edit = false;
            }
            if let Some(t) = go_color {
                self.target = t;
                self.side = Side::Color;
            }
            return;
        }
        let mut guide_kill: Option<(usize, usize)> = None;
        self.guide_hover = None;
        ui.add_space(4.0);
        ui.label(RichText::new("Costura da linha").strong());
        egui::ComboBox::from_id_salt("line_kind").selected_text(s.line.label()).width(220.0).show_ui(ui, |ui| {
            for k in LineKind::ALL {
                ui.selectable_value(&mut s.line, k, k.label());
            }
        });
        egui::Grid::new("line_grid").num_columns(2).show(ui, |ui| match s.line {
            LineKind::Running | LineKind::Triple => {
                ui.label("Frequência (comprimento do ponto)");
                ui.add(len_drag(&mut s.run_pitch, u).range(0.5..=10.0).speed(0.05));
                ui.end_row();
            }
            LineKind::Satin => {
                ui.label("Largura do zigue-zague");
                ui.add(len_drag(&mut s.satin_width, u).range(0.5..=12.0).speed(0.05));
                ui.end_row();
                ui.label("Densidade");
                ui.add(egui::DragValue::new(&mut s.satin_density).range(1.0..=10.0).speed(0.05).suffix(" linhas/mm"));
                ui.end_row();
            }
            LineKind::None => {}
        });
        ui.separator();
        ui.label(RichText::new("Costura da região").strong());
        egui::ComboBox::from_id_salt("fill_kind").selected_text(s.fill.label()).width(220.0).show_ui(ui, |ui| {
            for k in FillKind::ALL {
                ui.selectable_value(&mut s.fill, k, k.label());
            }
        });
        if s.fill != FillKind::None {
            egui::Grid::new("fill_grid").num_columns(2).show(ui, |ui| {
                ui.label("Densidade");
                ui.add(egui::DragValue::new(&mut s.fill_density).range(1.0..=10.0).speed(0.05).suffix(" linhas/mm"));
                ui.end_row();
                if s.fill == FillKind::Tatami {
                    ui.label("Frequência (comprimento do ponto)");
                    ui.add(len_drag(&mut s.fill_stitch_len, u).range(1.0..=10.0).speed(0.05));
                    ui.end_row();
                }
            });
            ui.add_space(2.0);
            ui.label("Direção da costura");
            ui.horizontal(|ui| {
                ui.radio_value(&mut s.dir_mode, DirMode::Auto, "Automática").on_hover_text("Os pontos acompanham as curvas de cada traço (letras, linhas, imagens de texto)");
                ui.radio_value(&mut s.dir_mode, DirMode::Fixed, "Travada");
                ui.radio_value(&mut s.dir_mode, DirMode::Manual, "Manual").on_hover_text("Desenhe linhas de orientação atravessando o objeto; os pontos seguem cada linha e mudam suavemente entre elas");
            });
            if s.dir_mode == DirMode::Manual {
                let n_guides: usize = shapes.iter().map(|&i| if let Body::Shape(sh) = &self.items[i].body { sh.guides.len() } else { 0 }).sum();
                ui.label(RichText::new(format!("{n_guides} linha(s) de orientação. Cada linha deve atravessar o objeto de uma borda à outra.")).small());
                ui.horizontal(|ui| {
                    if ui.selectable_label(self.tool == Tool::Guide, "↗ Desenhar linhas").on_hover_text("Arraste atravessando o objeto. Shift: ângulos de 15 em 15°. Botão direito sobre uma linha: apaga").clicked() {
                        self.tool = Tool::Guide;
                    }
                    if ui.add_enabled(n_guides > 0, egui::Button::new("🗑 Apagar linhas")).clicked() {
                        self.clear_guides();
                    }
                });
                if n_guides == 0 {
                    ui.label(RichText::new("Sem linhas, a costura usa o ângulo travado.").small());
                }
                // one row per line: hover highlights it, click picks it, 🗑 deletes only it
                let mut rows: Vec<(usize, usize, f64)> = Vec::new();
                for &i in &shapes {
                    if let Body::Shape(sh) = &self.items[i].body {
                        rows.extend(sh.guides.iter().enumerate().map(|(k, g)| (i, k, crate::guided::guide_angle(g))));
                    }
                }
                let mut kill = None;
                let many = shapes.len() > 1;
                for (i, k, ang) in rows {
                    ui.horizontal(|ui| {
                        let name = if many { format!("{} · linha {} — {ang:.0}°", self.items[i].name, k + 1) } else { format!("Linha {} — {ang:.0}°", k + 1) };
                        let r = ui.selectable_label(self.guide_sel == Some((i, k)), name);
                        if r.hovered() {
                            self.guide_hover = Some((i, k));
                        }
                        if r.clicked() {
                            self.guide_sel = Some((i, k));
                            self.tool = Tool::Guide;
                        }
                        let b = ui.small_button("🗑").on_hover_text("Apagar só esta linha");
                        if b.hovered() {
                            self.guide_hover = Some((i, k));
                        }
                        if b.clicked() {
                            kill = Some((i, k));
                        }
                    });
                }
                if let Some((i, k)) = kill {
                    guide_kill = Some((i, k));
                }
            }
            if s.dir_mode == DirMode::Fixed {
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut s.fill_angle).range(0.0..=179.0).speed(1.0).suffix("°"));
                    for a in [0.0, 45.0, 90.0, 135.0] {
                        if ui.selectable_label((s.fill_angle - a).abs() < 0.01, format!("{a:.0}°")).clicked() {
                            s.fill_angle = a;
                        }
                    }
                });
            } else if shapes.len() == 1 {
                if let Some(Body::Shape(sh)) = self.items.get(shapes[0]).map(|i| &i.body) {
                    let closed: Vec<Vec<P>> = sh.flat().into_iter().filter(|(v, c)| *c && v.len() >= 3).map(|(v, _)| v).collect();
                    let a = stitch::region_angle(&s, &closed);
                    ui.label(RichText::new(format!("Os pontos seguem as curvas de cada traço. Formas largas e arredondadas usam um ângulo só ({a:.0}°).")).small());
                }
            }
        }
        ui.separator();
        ui.label(RichText::new("Avançado").strong());
        ui.checkbox(&mut s.underlay, "Costura de base");
        ui.checkbox(&mut s.skip_under, "Furo: não bordar embaixo de outros")
            .on_hover_text("Ao costurar, este preenchimento pula as áreas cobertas pelos objetos fechados bordados depois dele (deixa 1 mm de sobra). O desenho da forma não muda.");
        egui::Grid::new("adv_grid").num_columns(2).show(ui, |ui| {
            ui.label("Compensação de puxada");
            ui.add(len_drag(&mut s.pull_comp, u).range(0.0..=2.0).speed(0.01));
            ui.end_row();
        });
        // one undo step per burst of edits (a drag on a value counts as one)
        let pointer_down = ui.input(|i| i.pointer.any_down());
        if !same_sew(&old, &s) {
            let step = !self.attr_edit;
            self.apply_sewing(&old, &s, step);
            self.attr_edit = pointer_down;
        } else if !pointer_down {
            self.attr_edit = false;
        }
        if let Some((i, k)) = guide_kill {
            self.delete_guide(i, k);
        }
        if !self.sel.is_empty() {
            ui.separator();
            self.measures_editor(ui);
            self.geometry_editor(ui);
        }
    }

    /// The measures of one selected rectangle or arc, editable after drawing.
    fn measures_editor(&mut self, ui: &mut egui::Ui) {
        let u = self.units;
        let [i] = self.sel[..] else { return };
        let Some(Body::Shape(sh)) = self.items.get(i).map(|x| &x.body) else { return };
        let Some(old) = sh.live_param() else { return };
        let mut prm = old;
        ui.label(RichText::new("Medidas da forma").strong());
        let max_r = prm.max_radius();
        match &mut prm.prim {
            Prim::RoundRect { r, .. } => {
                ui.horizontal(|ui| {
                    ui.label("Raio dos cantos");
                    ui.add(len_drag(r, u).range(0.0..=max_r).speed(0.1)).on_hover_text("0 = cantos retos; o maior valor deixa os lados curtos redondos");
                });
            }
            Prim::Arc { start, end, kind, .. } => {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("arc_kind_edit").selected_text(kind.label()).width(80.0).show_ui(ui, |ui| {
                        for k in ArcKind::ALL {
                            ui.selectable_value(kind, k, k.label());
                        }
                    });
                    ui.add(egui::DragValue::new(start).range(-360.0..=360.0).speed(1.0).suffix("°")).on_hover_text("Ângulo inicial");
                    ui.label("a");
                    ui.add(egui::DragValue::new(end).range(-360.0..=360.0).speed(1.0).suffix("°")).on_hover_text("Ângulo final");
                });
            }
        }
        ui.label(RichText::new("Editar os pontos à mão transforma a forma num contorno comum.").small().weak());
        if prm.prim != old.prim {
            let pointer_down = ui.input(|x| x.pointer.any_down());
            if !self.attr_edit {
                self.checkpoint();
            }
            self.attr_edit = pointer_down;
            if let Some(Body::Shape(sh)) = self.items.get_mut(i).map(|x| &mut x.body) {
                sh.set_param(prm);
            }
            self.items[i].touch();
            self.changed();
        }
        ui.separator();
    }

    fn geometry_editor(&mut self, ui: &mut egui::Ui) {
        let u = self.units;
        let b = self.sel_bbox();
        if !b.is_valid() {
            return;
        }
        ui.label(RichText::new("Tamanho e posição").strong());
        let (mut w, mut h, mut cx, mut cy) = (b.w(), b.h(), b.center().x, b.center().y);
        let mut ch = false;
        egui::Grid::new("geo").num_columns(4).show(ui, |ui| {
            ui.label("L");
            ch |= ui.add(len_drag(&mut w, u).range(1.0..=1000.0).speed(0.2)).changed();
            ui.label("A");
            ch |= ui.add(len_drag(&mut h, u).range(1.0..=1000.0).speed(0.2)).changed();
            ui.end_row();
            ui.label("X");
            ch |= ui.add(len_drag(&mut cx, u).speed(0.2)).changed();
            ui.label("Y");
            ch |= ui.add(len_drag(&mut cy, u).speed(0.2)).changed();
            ui.end_row();
        });
        // keep the proportions: the value that changed sets the other
        if ch && self.keep_ratio && b.w() > 0.01 && b.h() > 0.01 {
            if (w - b.w()).abs() > 1e-9 {
                h = b.h() * w / b.w();
            } else if (h - b.h()).abs() > 1e-9 {
                w = b.w() * h / b.h();
            }
        }
        let mut scale_now = false;
        let mut rotate_now = false;
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.keep_ratio, "Manter proporção").on_hover_text("Mudar a largura muda a altura na mesma medida (e vice-versa)");
        });
        ui.horizontal(|ui| {
            ui.label("Tamanho");
            ui.add(egui::DragValue::new(&mut self.scale_pct).range(1.0..=1000.0).speed(0.5).suffix(" %")).on_hover_text("100% = como está. Ex.: 50% deixa pela metade");
            if ui.button("Aplicar").on_hover_text("Muda o tamanho da seleção nessa porcentagem, a partir do centro").clicked() {
                scale_now = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label("Girar");
            ui.add(egui::DragValue::new(&mut self.rot_deg).range(-360.0..=360.0).speed(1.0).suffix(" °")).on_hover_text("Positivo gira no sentido do relógio");
            if ui.button("Aplicar").on_hover_text("Gira a seleção esse ângulo em volta do centro").clicked() {
                rotate_now = true;
            }
        });
        if scale_now && (self.scale_pct - 100.0).abs() > 1e-9 {
            let k = self.scale_pct / 100.0;
            self.transform_selected(Affine::scale_about(b.center(), k, k));
            self.status = format!("Tamanho em {:.0}%", self.scale_pct);
        }
        if rotate_now && self.rot_deg.abs() > 1e-9 {
            self.transform_selected(Affine::rotate_about(b.center(), self.rot_deg.to_radians()));
            self.status = format!("Girado {:.1}°", self.rot_deg);
        }
        if ch {
            let c = b.center();
            let t1 = Affine::scale_about(c, w / b.w().max(0.01), h / b.h().max(0.01));
            let t2 = Affine::translate(cx - c.x, cy - c.y);
            self.checkpoint();
            for &i in &self.sel {
                if let Some(it) = self.items.get_mut(i) {
                    it.transform(&t1);
                    it.transform(&t2);
                }
            }
            self.changed();
        }
    }

    fn text_pane(&mut self, ui: &mut egui::Ui) {
        let u = self.units;
        ui.label("Texto (Enter = nova linha):");
        ui.add(egui::TextEdit::multiline(&mut self.text).desired_rows(3).desired_width(f32::INFINITY));
        ui.add_space(4.0);
        if self.fonts.is_empty() {
            ui.colored_label(Color32::RED, "Nenhuma fonte TTF/OTF encontrada no sistema.");
        } else {
            let cur = self.fonts.get(self.font_idx).and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            egui::ComboBox::from_id_salt("font").selected_text(cur).width(230.0).show_ui(ui, |ui| {
                for (i, f) in self.fonts.iter().enumerate() {
                    let n = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    ui.selectable_value(&mut self.font_idx, i, n);
                }
            });
        }
        egui::Grid::new("txt").num_columns(2).show(ui, |ui| {
            ui.label("Altura das letras");
            ui.add(len_drag(&mut self.text_size, u).range(3.0..=150.0).speed(0.1));
            ui.end_row();
            ui.label("Espaçamento");
            ui.add(len_drag(&mut self.text_spacing, u).range(-5.0..=30.0).speed(0.05));
            ui.end_row();
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button("Inserir no centro").clicked() {
                self.place_text(p(0.0, 0.0));
            }
            if ui.button("Clicar no desenho…").clicked() {
                self.tool = Tool::Text;
            }
        });
        ui.label(RichText::new("O texto vira uma forma editável com preenchimento cetim; troque a costura na aba Costura.").small());
    }

    fn place_text(&mut self, at: P) {
        let Some(font) = self.fonts.get(self.font_idx).cloned() else {
            self.status = "Nenhuma fonte disponível".into();
            return;
        };
        match text::text_shapes(&font, &self.text, self.text_size, self.text_spacing, at) {
            Ok(letters) => {
                self.checkpoint();
                let start = self.items.len();
                for (name, mut shape) in letters {
                    shape.sew.fill_color = self.defaults.fill_color;
                    shape.sew.line_color = self.defaults.line_color;
                    self.items.push(Item::shape(name, shape));
                }
                self.sel = (start..self.items.len()).collect();
                self.changed();
                self.status = format!("{} letras criadas: clique numa letra para editá-la sozinha", self.items.len() - start);
            }
            Err(e) => self.status = format!("Texto: {e}"),
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let picked = self.files.ui(ctx);
        let from_start = self.from_start;
        if !self.files.open || self.files.purpose != Purpose::Import {
            self.from_start = false;
        }
        if let Some(path) = picked {
            match self.files.purpose {
                Purpose::Import if from_start => self.open_from_start(path),
                Purpose::Import | Purpose::OpenProject => self.open_path(path),
                Purpose::TemplateImage => self.load_template(&path, false),
                Purpose::PickFolder => {
                    self.batch.folder = path.display().to_string();
                    self.batch.cached_folder = None;
                    self.batch.report = None;
                    self.batch.error = None;
                }
                Purpose::ImportChart => self.import_chart_file(&path),
                Purpose::ExportChart => self.export_chart_file(&path),
                purpose => self.save_to(purpose, path),
            }
        }

        let (mut close_trace, mut do_trace, mut as_template) = (false, false, false);
        if let Some(t) = &mut self.trace_dlg {
            egui::Window::new("Imagem para pontos de bordado").collapsible(false).resizable(false).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let size = t.tex.resolution_vec2();
                    let s = (260.0 / size.x).min(220.0 / size.y);
                    ui.add(egui::Image::new(&t.tex).fit_to_exact_size(size * s));
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&t.name).strong());
                        ui.label(format!("{} × {} px", t.img.width(), t.img.height()));
                        ui.add(egui::Slider::new(&mut t.opts.colors, 1..=12).text("Número de cores"));
                        ui.add(egui::Slider::new(&mut t.opts.width_mm, 10.0..=400.0).text("Largura (mm)"));
                        ui.add(egui::Slider::new(&mut t.opts.min_area_mm2, 0.5..=50.0).logarithmic(true).text("Detalhe mínimo (mm²)"));
                        ui.checkbox(&mut t.opts.remove_bg, "Ignorar o fundo");
                        ui.checkbox(&mut t.opts.smooth, "Suavizar contornos");
                        ui.checkbox(&mut t.opts.outline, "Contorno em ponto corrido");
                        egui::ComboBox::from_id_salt("trace_fill").selected_text(t.opts.fill.label()).show_ui(ui, |ui| {
                            for k in [FillKind::Tatami, FillKind::Satin] {
                                ui.selectable_value(&mut t.opts.fill, k, k.label());
                            }
                        });
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("✨ Converter em pontos").strong()).clicked() {
                        do_trace = true;
                    }
                    if ui.button("🖼 Usar como modelo de fundo").clicked() {
                        as_template = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        close_trace = true;
                    }
                });
            });
        }
        if do_trace {
            if let Some(t) = self.trace_dlg.take() {
                let items = trace::trace(&t.img, &t.opts);
                if items.is_empty() {
                    self.status = "Nada para converter (tente mais cores ou desmarque 'Ignorar o fundo')".into();
                } else {
                    self.status = format!("Imagem convertida: {} regiões de cor", items.len());
                    self.add_items(items, false);
                }
            }
        } else if as_template {
            if let Some(t) = self.trace_dlg.take() {
                let aspect = t.img.height() as f64 / t.img.width().max(1) as f64;
                self.template = Some(Template { tex: t.tex, aspect, center: p(0.0, 0.0), width_mm: t.opts.width_mm, opacity: 0.5, visible: true, above: false });
            }
        } else if close_trace {
            self.trace_dlg = None;
        }

        self.colors_dialog(ctx);

        if self.design_dlg {
            let mut open = true;
            egui::Window::new("Configurações do desenho").open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
                ui.label("Tamanho do bastidor (página):");
                self.hoop_combo(ui);
                ui.horizontal(|ui| {
                    ui.label("Personalizado:");
                    let (mut w, mut h) = (self.hoop.w, self.hoop.h);
                    let a = ui.add(egui::DragValue::new(&mut w).range(30.0..=500.0).suffix(" mm")).changed();
                    ui.label("×");
                    let b = ui.add(egui::DragValue::new(&mut h).range(30.0..=500.0).suffix(" mm")).changed();
                    if (a || b) && (self.hoop.w != w || self.hoop.h != h) {
                        self.hoop = Hoop { w, h };
                        self.edits += 1;
                    }
                });
                self.tecido_row(ui, "dlg_tecido");
                ui.label("Nome do bordado (gravado no PES):");
                if ui.text_edit_singleline(&mut self.doc_name).changed() {
                    self.edits += 1;
                }
            });
            self.design_dlg = open;
        }
    }

    fn set_chart(&mut self, key: &str) -> Result<charts::Chart, String> {
        let c = charts::set_current(key)?;
        save_setting("cartela", c.id.as_str());
        Ok(c)
    }

    fn open_charts_window(&mut self, select_id: Option<&str>) {
        let list = charts::all();
        let want = select_id.map(String::from).unwrap_or_else(|| charts::current().id);
        let chosen = list.iter().find(|c| c.id == want).or_else(|| list.first()).cloned();
        self.charts_dlg.open = true;
        self.charts_dlg.delete_confirm = None;
        self.charts_dlg.msg.clear();
        self.charts_dlg.msg_err = false;
        self.charts_dlg.dirty = false;
        if let Some(ch) = chosen {
            self.charts_dlg.selected_id = ch.id.clone();
            self.charts_dlg.edit_orig_id = ch.id.clone();
            self.charts_dlg.edit = Some(ch);
        } else {
            self.charts_dlg.selected_id.clear();
            self.charts_dlg.edit_orig_id.clear();
            self.charts_dlg.edit = None;
        }
    }

    fn open_swap_window(&mut self, target_id: Option<&str>) {
        self.swap_dlg.open = true;
        self.swap_dlg.target_id = target_id.map(String::from).unwrap_or_else(|| charts::current().id);
        self.swap_dlg.result.clear();
        self.swap_dlg.result_err = false;
    }

    fn import_chart_file(&mut self, path: &Path) {
        match charts::import_file(path) {
            Ok(ch) => {
                let n = ch.linhas.len();
                let msg = if n == 1 {
                    format!("Cartela \"{}\" importada (1 cor).", ch.nome)
                } else {
                    format!("Cartela \"{}\" importada ({n} cores).", ch.nome)
                };
                self.charts_dlg.selected_id = ch.id.clone();
                self.charts_dlg.edit_orig_id = ch.id.clone();
                self.charts_dlg.edit = Some(ch);
                self.charts_dlg.dirty = false;
                self.charts_dlg.delete_confirm = None;
                self.charts_dlg.msg = msg.clone();
                self.charts_dlg.msg_err = false;
                self.status = msg;
            }
            Err(e) => {
                self.charts_dlg.msg = e.clone();
                self.charts_dlg.msg_err = true;
                self.status = format!("Erro ao importar cartela: {e}");
            }
        }
    }

    fn export_chart_file(&mut self, path: &Path) {
        let Some(ch) = self.export_chart.take() else { return };
        let csv = charts::to_csv(&ch);
        match std::fs::write(path, csv) {
            Ok(()) => {
                let msg = format!("Cartela \"{}\" exportada em {}.", ch.nome, path.display());
                self.charts_dlg.msg = msg.clone();
                self.charts_dlg.msg_err = false;
                self.status = msg;
            }
            Err(e) => {
                let msg = format!("Erro ao exportar cartela: {e}");
                self.charts_dlg.msg = msg.clone();
                self.charts_dlg.msg_err = true;
                self.status = msg;
            }
        }
    }

    fn charts_window(&mut self, ctx: &egui::Context) {
        if !self.charts_dlg.open {
            return;
        }
        let list = charts::all();
        let cur_id = charts::current().id;
        if self.charts_dlg.selected_id.is_empty() || !list.iter().any(|c| c.id == self.charts_dlg.selected_id) {
            if let Some(ch) = list.iter().find(|c| c.id == cur_id).or_else(|| list.first()).cloned() {
                self.charts_dlg.selected_id = ch.id.clone();
                self.charts_dlg.edit_orig_id = ch.id.clone();
                self.charts_dlg.edit = Some(ch);
                self.charts_dlg.dirty = false;
                self.charts_dlg.delete_confirm = None;
            }
        } else if self.charts_dlg.edit.is_none() {
            if let Some(ch) = list.iter().find(|c| c.id == self.charts_dlg.selected_id).cloned() {
                self.charts_dlg.edit_orig_id = ch.id.clone();
                self.charts_dlg.edit = Some(ch);
                self.charts_dlg.dirty = false;
            }
        }

        let mut open = true;
        let mut select_chart: Option<charts::Chart> = None;
        let mut use_id: Option<String> = None;
        let mut open_swap: Option<String> = None;
        let mut do_new = false;
        let mut do_delete: Option<String> = None;
        let mut do_import = false;
        let mut do_export = false;
        let mut do_save = false;

        egui::Window::new("Cartelas de linha")
            .open(&mut open)
            .default_size([780.0, 520.0])
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                let selected_id = self.charts_dlg.selected_id.clone();
                let selected_fixa = self.charts_dlg.edit.as_ref().map_or(true, |c| c.fixa);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(235.0);
                        ui.label(RichText::new("Cartelas").strong());
                        egui::ScrollArea::vertical()
                            .id_salt("charts_list_scroll")
                            .max_height(250.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for ch in &list {
                                    let mut label = ch.nome.clone();
                                    if ch.fixa {
                                        label.push_str(" (do programa)");
                                    }
                                    if ch.id == cur_id {
                                        label.push_str(" ✔ em uso");
                                    }
                                    let is_sel = selected_id == ch.id;
                                    if ui.selectable_label(is_sel, label).clicked() && !is_sel {
                                        select_chart = Some(ch.clone());
                                    }
                                }
                            });
                        ui.add_space(6.0);
                        ui.separator();
                        let bw = egui::vec2(225.0, 0.0);
                        if ui
                            .add_enabled(!selected_id.is_empty() && selected_id != cur_id, egui::Button::new("Usar esta cartela").min_size(bw))
                            .on_hover_text("Define esta cartela como a cartela em uso nos seletores de cor.")
                            .clicked()
                        {
                            use_id = Some(selected_id.clone());
                        }
                        if ui
                            .add(egui::Button::new("Trocar cores para outra cartela…").min_size(bw))
                            .on_hover_text("Troca cada cor do desenho pela mais parecida de outra cartela.")
                            .clicked()
                        {
                            open_swap = Some(selected_id.clone());
                        }
                        if ui
                            .add_enabled(!selected_id.is_empty(), egui::Button::new("Nova cartela").min_size(bw))
                            .on_hover_text("Cria uma nova cartela editável copiando a cartela selecionada.")
                            .clicked()
                        {
                            do_new = true;
                        }
                        let confirming = !selected_fixa && self.charts_dlg.delete_confirm.as_deref() == Some(selected_id.as_str());
                        if confirming {
                            ui.horizontal(|ui| {
                                let btn = egui::Button::new(RichText::new("Apagar de vez?").color(Color32::WHITE))
                                    .fill(Color32::from_rgb(190, 50, 50));
                                if ui.add(btn).on_hover_text("Confirma a exclusão permanente desta cartela.").clicked() {
                                    do_delete = Some(selected_id.clone());
                                }
                                if ui.button("Cancelar").on_hover_text("Cancela a exclusão da cartela.").clicked() {
                                    self.charts_dlg.delete_confirm = None;
                                }
                            });
                        } else if ui
                            .add_enabled(!selected_fixa && !selected_id.is_empty(), egui::Button::new("Apagar cartela").min_size(bw))
                            .on_hover_text("Apaga a cartela selecionada (somente cartelas criadas ou importadas por você).")
                            .clicked()
                        {
                            self.charts_dlg.delete_confirm = Some(selected_id.clone());
                        }
                        ui.separator();
                        if ui
                            .add(egui::Button::new("Importar CSV…").min_size(bw))
                            .on_hover_text("Importa uma cartela de linhas a partir de um arquivo CSV.")
                            .clicked()
                        {
                            do_import = true;
                        }
                        if ui
                            .add_enabled(self.charts_dlg.edit.is_some(), egui::Button::new("Exportar CSV…").min_size(bw))
                            .on_hover_text("Exporta a cartela selecionada para um arquivo CSV.")
                            .clicked()
                        {
                            do_export = true;
                        }
                    });

                    ui.separator();

                    ui.vertical(|ui| {
                        if !self.charts_dlg.msg.is_empty() {
                            let col = if self.charts_dlg.msg_err {
                                Color32::from_rgb(220, 80, 70)
                            } else {
                                Color32::from_rgb(40, 170, 70)
                            };
                            ui.add(egui::Label::new(RichText::new(&self.charts_dlg.msg).small().color(col)).wrap());
                            ui.add_space(4.0);
                        }
                        let mut made_dirty = false;
                        if let Some(ch) = &mut self.charts_dlg.edit {
                            let count_txt = if ch.linhas.len() == 1 {
                                "1 cor".to_string()
                            } else {
                                format!("{} cores", ch.linhas.len())
                            };
                            if ch.fixa {
                                ui.horizontal(|ui| {
                                    ui.heading(ch.nome.as_str());
                                    ui.label(RichText::new("(do programa)").weak());
                                });
                                ui.label(RichText::new(format!("Origem: {} · {count_txt}", ch.origem)).small().weak());
                                ui.separator();
                                egui::ScrollArea::vertical()
                                    .id_salt("chart_readonly_table")
                                    .max_height(380.0)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        egui::Grid::new("chart_ro_grid").num_columns(3).striped(true).spacing([10.0, 4.0]).show(ui, |ui| {
                                            ui.label(RichText::new("Cor").strong());
                                            ui.label(RichText::new("Código").strong());
                                            ui.label(RichText::new("Nome").strong());
                                            ui.end_row();
                                            for l in &ch.linhas {
                                                let (r, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), Sense::hover());
                                                let col = Color32::from_rgb(l.rgb[0], l.rgb[1], l.rgb[2]);
                                                ui.painter().rect_filled(r, 3.0, col);
                                                ui.painter().rect_stroke(r, 3.0, Stroke::new(1.0, Color32::from_gray(130)), StrokeKind::Inside);
                                                ui.label(l.codigo.as_str());
                                                ui.label(l.nome.as_str());
                                                ui.end_row();
                                            }
                                        });
                                    });
                            } else {
                                egui::Grid::new("chart_meta_grid").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                                    ui.label("Nome:");
                                    if ui.add(egui::TextEdit::singleline(&mut ch.nome).desired_width(280.0)).changed() {
                                        made_dirty = true;
                                    }
                                    ui.end_row();
                                    ui.label("Origem:");
                                    if ui.add(egui::TextEdit::singleline(&mut ch.origem).desired_width(280.0)).changed() {
                                        made_dirty = true;
                                    }
                                    ui.end_row();
                                });
                                let info = if self.charts_dlg.dirty || made_dirty {
                                    format!("{count_txt} · alterações não salvas")
                                } else {
                                    count_txt
                                };
                                ui.label(RichText::new(info).small().weak());
                                ui.separator();
                                let mut remove_row: Option<usize> = None;
                                egui::ScrollArea::vertical()
                                    .id_salt("chart_edit_table")
                                    .max_height(300.0)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        egui::Grid::new("chart_edit_grid").num_columns(5).striped(true).spacing([8.0, 4.0]).show(ui, |ui| {
                                            ui.label(RichText::new("Cor").strong());
                                            ui.label(RichText::new("Código").strong());
                                            ui.label(RichText::new("Nome").strong());
                                            ui.label(RichText::new("Alterar").strong());
                                            ui.label("");
                                            ui.end_row();
                                            for (idx, l) in ch.linhas.iter_mut().enumerate() {
                                                let (r, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), Sense::hover());
                                                let col = Color32::from_rgb(l.rgb[0], l.rgb[1], l.rgb[2]);
                                                ui.painter().rect_filled(r, 3.0, col);
                                                ui.painter().rect_stroke(r, 3.0, Stroke::new(1.0, Color32::from_gray(130)), StrokeKind::Inside);
                                                if ui.add(egui::TextEdit::singleline(&mut l.codigo).desired_width(72.0)).changed() {
                                                    made_dirty = true;
                                                }
                                                if ui.add(egui::TextEdit::singleline(&mut l.nome).desired_width(170.0)).changed() {
                                                    made_dirty = true;
                                                }
                                                if ui.color_edit_button_srgb(&mut l.rgb).on_hover_text("Escolher a cor desta linha.").changed() {
                                                    made_dirty = true;
                                                }
                                                if ui.button("Apagar").on_hover_text("Remove esta cor da cartela.").clicked() {
                                                    remove_row = Some(idx);
                                                }
                                                ui.end_row();
                                            }
                                        });
                                    });
                                if let Some(idx) = remove_row {
                                    if idx < ch.linhas.len() {
                                        ch.linhas.remove(idx);
                                        made_dirty = true;
                                    }
                                }
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    if ui
                                        .button("+ Adicionar cor")
                                        .on_hover_text("Adiciona uma nova cor ao final da cartela.")
                                        .clicked()
                                    {
                                        let codigo = next_free_code(&ch.linhas);
                                        ch.linhas.push(threads::Linha {
                                            cartela: ch.nome.clone(),
                                            codigo,
                                            nome: "Nova cor".into(),
                                            rgb: [160, 160, 160],
                                        });
                                        made_dirty = true;
                                    }
                                    if ui
                                        .button(RichText::new("Salvar").strong())
                                        .on_hover_text("Salva as alterações desta cartela.")
                                        .clicked()
                                    {
                                        do_save = true;
                                    }
                                });
                            }
                        }
                        if made_dirty {
                            self.charts_dlg.dirty = true;
                        }
                    });
                });
            });

        if let Some(ch) = select_chart {
            self.charts_dlg.selected_id = ch.id.clone();
            self.charts_dlg.edit_orig_id = ch.id.clone();
            self.charts_dlg.edit = Some(ch);
            self.charts_dlg.dirty = false;
            self.charts_dlg.delete_confirm = None;
            self.charts_dlg.msg.clear();
            self.charts_dlg.msg_err = false;
        }
        if let Some(id) = use_id {
            match self.set_chart(&id) {
                Ok(ch) => {
                    let msg = format!("Cartela em uso: {}.", ch.nome);
                    self.charts_dlg.msg = msg.clone();
                    self.charts_dlg.msg_err = false;
                    self.status = msg;
                }
                Err(e) => {
                    self.charts_dlg.msg = e.clone();
                    self.charts_dlg.msg_err = true;
                    self.status = e;
                }
            }
        }
        if let Some(id) = open_swap {
            self.open_swap_window(Some(&id));
        }
        if do_new {
            if let Some(src) = self.charts_dlg.edit.clone().or_else(|| list.iter().find(|c| c.id == self.charts_dlg.selected_id).cloned()) {
                let nome = unique_chart_name("Minha cartela", &list);
                let id = charts::slug(&nome);
                let mut linhas = src.linhas;
                for l in &mut linhas {
                    l.cartela = nome.clone();
                }
                let new_chart = charts::Chart {
                    id: id.clone(),
                    nome: nome.clone(),
                    origem: "Criada no OpenStitch".into(),
                    fixa: false,
                    linhas,
                };
                match charts::save_user(&new_chart) {
                    Ok(_) => {
                        let msg = format!("Nova cartela \"{nome}\" criada.");
                        self.charts_dlg.selected_id = id.clone();
                        self.charts_dlg.edit_orig_id = id;
                        self.charts_dlg.edit = Some(new_chart);
                        self.charts_dlg.dirty = false;
                        self.charts_dlg.delete_confirm = None;
                        self.charts_dlg.msg = msg.clone();
                        self.charts_dlg.msg_err = false;
                        self.status = msg;
                    }
                    Err(e) => {
                        self.charts_dlg.msg = e.clone();
                        self.charts_dlg.msg_err = true;
                        self.status = e;
                    }
                }
            }
        }
        if let Some(del_id) = do_delete {
            match charts::delete_user(&del_id) {
                Ok(()) => {
                    if cur_id == del_id {
                        let _ = self.set_chart(charts::DEFAULT_ID);
                    }
                    let next_list = charts::all();
                    let next = next_list
                        .iter()
                        .find(|c| c.id == charts::current().id)
                        .or_else(|| next_list.first())
                        .cloned();
                    if let Some(c) = next {
                        self.charts_dlg.selected_id = c.id.clone();
                        self.charts_dlg.edit_orig_id = c.id.clone();
                        self.charts_dlg.edit = Some(c);
                    } else {
                        self.charts_dlg.selected_id.clear();
                        self.charts_dlg.edit_orig_id.clear();
                        self.charts_dlg.edit = None;
                    }
                    self.charts_dlg.dirty = false;
                    self.charts_dlg.delete_confirm = None;
                    let msg = "Cartela apagada.".to_string();
                    self.charts_dlg.msg = msg.clone();
                    self.charts_dlg.msg_err = false;
                    self.status = msg;
                }
                Err(e) => {
                    self.charts_dlg.msg = e.clone();
                    self.charts_dlg.msg_err = true;
                    self.charts_dlg.delete_confirm = None;
                    self.status = e;
                }
            }
        }
        if do_save {
            if let Some(mut ch) = self.charts_dlg.edit.clone() {
                ch.nome = ch.nome.trim().to_string();
                ch.origem = ch.origem.trim().to_string();
                if ch.nome.is_empty() {
                    self.charts_dlg.msg = "Informe um nome para a cartela.".into();
                    self.charts_dlg.msg_err = true;
                } else if ch.linhas.is_empty() {
                    self.charts_dlg.msg = "A cartela precisa ter pelo menos uma cor.".into();
                    self.charts_dlg.msg_err = true;
                } else {
                    let old_id = self.charts_dlg.edit_orig_id.clone();
                    let new_id = charts::slug(&ch.nome);
                    let conflict_builtin = charts::builtin().iter().any(|b| b.id == new_id);
                    let conflict_other = new_id != old_id && list.iter().any(|c| c.id == new_id);
                    if conflict_builtin {
                        self.charts_dlg.msg = "Este nome já é usado por uma cartela do programa.".into();
                        self.charts_dlg.msg_err = true;
                    } else if conflict_other {
                        self.charts_dlg.msg = "Já existe outra cartela com este nome.".into();
                        self.charts_dlg.msg_err = true;
                    } else {
                        ch.id = new_id.clone();
                        ch.fixa = false;
                        if ch.origem.is_empty() {
                            ch.origem = "Criada no OpenStitch".into();
                        }
                        for l in &mut ch.linhas {
                            l.cartela = ch.nome.clone();
                        }
                        match charts::save_user(&ch) {
                            Ok(_) => {
                                if !old_id.is_empty() && old_id != new_id {
                                    let _ = charts::delete_user(&old_id);
                                    if cur_id == old_id {
                                        let _ = self.set_chart(&new_id);
                                    }
                                } else if cur_id == new_id {
                                    let _ = self.set_chart(&new_id);
                                }
                                let msg = format!("Cartela \"{}\" salva.", ch.nome);
                                self.charts_dlg.selected_id = new_id.clone();
                                self.charts_dlg.edit_orig_id = new_id;
                                self.charts_dlg.edit = Some(ch);
                                self.charts_dlg.dirty = false;
                                self.charts_dlg.msg = msg.clone();
                                self.charts_dlg.msg_err = false;
                                self.status = msg;
                            }
                            Err(e) => {
                                self.charts_dlg.msg = e.clone();
                                self.charts_dlg.msg_err = true;
                                self.status = e;
                            }
                        }
                    }
                }
            }
        }
        if do_import {
            self.files.show_for(Purpose::ImportChart, "");
        }
        if do_export {
            if let Some(mut ch) = self.charts_dlg.edit.clone() {
                for l in &mut ch.linhas {
                    l.cartela = ch.nome.clone();
                }
                let fname = if ch.id.is_empty() { charts::slug(&ch.nome) } else { ch.id.clone() };
                self.export_chart = Some(ch);
                self.files.show_for(Purpose::ExportChart, &fname);
            }
        }
        if !open {
            self.charts_dlg.open = false;
            self.charts_dlg.delete_confirm = None;
        }
    }

    fn swap_chart_window(&mut self, ctx: &egui::Context) {
        if !self.swap_dlg.open {
            return;
        }
        let all = charts::all();
        if self.swap_dlg.target_id.is_empty() || !all.iter().any(|c| c.id == self.swap_dlg.target_id) {
            self.swap_dlg.target_id = all
                .iter()
                .find(|c| c.id == charts::DEFAULT_ID)
                .or_else(|| all.first())
                .map(|c| c.id.clone())
                .unwrap_or_else(|| charts::DEFAULT_ID.to_string());
        }
        let target = all
            .iter()
            .find(|c| c.id == self.swap_dlg.target_id)
            .cloned()
            .unwrap_or_else(charts::opencolours);
        let used = charts::used_colors(&self.items);

        let mut open = true;
        let mut do_apply = false;
        let mut close_btn = false;

        egui::Window::new("Trocar cores para outra cartela")
            .open(&mut open)
            .default_size([520.0, 400.0])
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Cartela de destino:");
                    let mut picked_id = self.swap_dlg.target_id.clone();
                    egui::ComboBox::from_id_salt("swap_target_chart")
                        .selected_text(target.nome.as_str())
                        .width(240.0)
                        .show_ui(ui, |ui| {
                            for ch in &all {
                                ui.selectable_value(&mut picked_id, ch.id.clone(), ch.nome.as_str());
                            }
                        })
                        .response
                        .on_hover_text("Troca cada cor do desenho pela mais parecida desta cartela.");
                    if picked_id != self.swap_dlg.target_id {
                        self.swap_dlg.target_id = picked_id;
                        self.swap_dlg.result.clear();
                        self.swap_dlg.result_err = false;
                    }
                });
                ui.add_space(6.0);
                if used.is_empty() {
                    ui.label(RichText::new("O desenho não tem cores usadas.").weak());
                } else {
                    let lbl = if used.len() == 1 {
                        "1 cor usada no desenho:".to_string()
                    } else {
                        format!("{} cores usadas no desenho:", used.len())
                    };
                    ui.label(RichText::new(lbl).small().weak());
                    egui::ScrollArea::vertical()
                        .id_salt("swap_preview_scroll")
                        .max_height(250.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Grid::new("swap_preview_grid").num_columns(5).striped(true).spacing([8.0, 4.0]).show(ui, |ui| {
                                for &old in &used {
                                    let (r1, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), Sense::hover());
                                    ui.painter().rect_filled(r1, 3.0, c32(old));
                                    ui.painter().rect_stroke(r1, 3.0, Stroke::new(1.0, Color32::from_gray(130)), StrokeKind::Inside);
                                    ui.label(threads::label(old));
                                    ui.label("→");
                                    if let Some(i) = charts::nearest_in(&target, threads::rgb(old)) {
                                        let e = &target.linhas[i];
                                        let (r2, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), Sense::hover());
                                        let col = Color32::from_rgb(e.rgb[0], e.rgb[1], e.rgb[2]);
                                        ui.painter().rect_filled(r2, 3.0, col);
                                        ui.painter().rect_stroke(r2, 3.0, Stroke::new(1.0, Color32::from_gray(130)), StrokeKind::Inside);
                                        ui.label(chart_entry_label(&target.id, e));
                                    } else {
                                        ui.label("—");
                                        ui.label("—");
                                    }
                                    ui.end_row();
                                }
                            });
                        });
                }
                ui.add_space(6.0);
                ui.separator();
                ui.horizontal(|ui| {
                    let can = !used.is_empty() && !target.linhas.is_empty();
                    if ui
                        .add_enabled(can, egui::Button::new(RichText::new("Aplicar").strong()))
                        .on_hover_text("Troca cada cor do desenho pela mais parecida desta cartela e passa a usá-la (Ctrl+Z desfaz).")
                        .clicked()
                    {
                        do_apply = true;
                    }
                    if ui.button("Fechar").on_hover_text("Fecha esta janela.").clicked() {
                        close_btn = true;
                    }
                });
                if !self.swap_dlg.result.is_empty() {
                    ui.add_space(4.0);
                    if self.swap_dlg.result_err {
                        ui.colored_label(Color32::from_rgb(220, 80, 70), &self.swap_dlg.result);
                    } else {
                        ui.label(RichText::new(&self.swap_dlg.result).strong());
                    }
                }
            });

        if do_apply {
            let before = self.items.clone();
            match charts::convert_colors(&mut self.items, &target) {
                Ok(pairs) => {
                    let after = std::mem::replace(&mut self.items, before);
                    self.checkpoint();
                    self.items = after;
                    self.changed();
                    self.rebuild();
                    let _ = self.set_chart(&target.id);
                    let n = pairs.len();
                    let msg = if n == 1 {
                        format!("1 cor trocada para {}.", target.nome)
                    } else {
                        format!("{n} cores trocadas para {}.", target.nome)
                    };
                    self.swap_dlg.result = msg.clone();
                    self.swap_dlg.result_err = false;
                    self.status = msg;
                }
                Err(e) => {
                    self.items = before;
                    self.swap_dlg.result = e.clone();
                    self.swap_dlg.result_err = true;
                    self.status = e;
                }
            }
        }
        if close_btn || !open {
            self.swap_dlg.open = false;
        }
    }

    fn batch_window(&mut self, ctx: &egui::Context) {
        #[cfg(test)]
        {
            self.batch_convert_rect = None;
        }
        if !self.batch.open {
            return;
        }
        let trimmed = self.batch.folder.trim().to_string();
        let dir_ok = Path::new(&trimmed).is_dir();
        if self.batch.cached_folder.as_deref() != Some(trimmed.as_str()) {
            self.batch.cached_count = if dir_ok { batch::embroidery_files(Path::new(&trimmed)).len() } else { 0 };
            self.batch.cached_folder = Some(trimmed.clone());
        }
        let count = self.batch.cached_count;
        let mut open = true;
        let mut pick_folder = false;
        let mut do_convert = false;
        let mut close_btn = false;
        #[cfg(test)]
        let mut convert_rect = None;

        egui::Window::new("Converter pasta")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([520.0, 320.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Pasta:")
                        .on_hover_text("Pasta onde estão os arquivos de bordado (sem subpastas)");
                    let edit = ui
                        .add(egui::TextEdit::singleline(&mut self.batch.folder).desired_width(320.0))
                        .on_hover_text("Caminho da pasta com os arquivos de bordado");
                    if edit.changed() {
                        self.batch.report = None;
                        self.batch.error = None;
                    }
                    if ui
                        .button("Escolher…")
                        .on_hover_text("Escolher uma pasta no computador")
                        .clicked()
                    {
                        pick_folder = true;
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("Formato:")
                        .on_hover_text("Formato em que os novos arquivos serão gravados");
                    let cur = self.batch.format;
                    egui::ComboBox::from_id_salt("batch_format")
                        .selected_text(cur.label())
                        .width(120.0)
                        .show_ui(ui, |ui| {
                            for f in Format::ALL.iter().copied().filter(|f| f.can_write()) {
                                ui.selectable_value(&mut self.batch.format, f, f.label())
                                    .on_hover_text(f.hint());
                            }
                        })
                        .response
                        .on_hover_text(cur.hint());
                });
                ui.add_space(4.0);
                let found_txt = if !dir_ok {
                    "Informe uma pasta existente.".to_string()
                } else if count == 0 {
                    "Nenhum arquivo de bordado encontrado nesta pasta.".to_string()
                } else if count == 1 {
                    "1 arquivo de bordado encontrado nesta pasta.".to_string()
                } else {
                    format!("{count} arquivos de bordado encontrados nesta pasta.")
                };
                ui.label(found_txt);
                ui.label(
                    RichText::new(format!(
                        "Os arquivos novos vão para a subpasta convertidos-{}; nada é substituído.",
                        self.batch.format.ext()
                    ))
                    .small()
                    .weak(),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let r = ui
                        .add_enabled(count > 0, egui::Button::new(RichText::new("Converter").strong()))
                        .on_hover_text("Converte os arquivos de bordado desta pasta para o formato escolhido");
                    #[cfg(test)]
                    {
                        convert_rect = Some(r.rect);
                    }
                    if r.clicked() {
                        do_convert = true;
                    }
                    if ui.button("Fechar").on_hover_text("Fechar esta janela").clicked() {
                        close_btn = true;
                    }
                });
                if let Some(err) = &self.batch.error {
                    ui.add_space(4.0);
                    ui.colored_label(Color32::from_rgb(220, 80, 70), err);
                }
                if let Some(rep) = &self.batch.report {
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add(egui::Label::new(RichText::new(rep.summary()).strong()).wrap());
                    let failed: Vec<&batch::BatchItem> = rep.items.iter().filter(|it| it.error.is_some()).collect();
                    if !failed.is_empty() {
                        ui.add_space(4.0);
                        ui.label(RichText::new("Arquivos não convertidos:").small().weak());
                        egui::ScrollArea::vertical()
                            .id_salt("batch_failed_scroll")
                            .max_height(140.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for it in failed {
                                    let name = it
                                        .source
                                        .file_name()
                                        .map(|s| s.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| it.source.display().to_string());
                                    let reason = it.error.as_deref().unwrap_or("");
                                    ui.add(egui::Label::new(RichText::new(format!("{name}: {reason}")).color(Color32::from_rgb(220, 90, 70))).wrap());
                                }
                            });
                    }
                }
            });
        #[cfg(test)]
        {
            self.batch_convert_rect = convert_rect;
        }
        if pick_folder {
            self.files.show_for(Purpose::PickFolder, self.batch.folder.trim());
        }
        if do_convert {
            let dir = Path::new(self.batch.folder.trim());
            match batch::convert_folder(dir, self.batch.format, &self.dst) {
                Ok(rep) => {
                    self.status = rep.summary();
                    self.batch.report = Some(rep);
                    self.batch.error = None;
                }
                Err(e) => {
                    self.batch.error = Some(e.clone());
                    self.batch.report = None;
                    self.status = format!("Converter pasta: {e}");
                }
            }
        }
        if close_btn || !open {
            self.batch.open = false;
        }
    }

    fn colors_dialog(&mut self, ctx: &egui::Context) {
        #[cfg(test)]
        {
            self.colors_open_rect = None;
            self.colors_cancel_rect = None;
        }
        if self.colors_dlg.is_none() {
            return;
        }
        let th = self.theme();
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        let mut pick_err: Option<String> = None;
        #[cfg(test)]
        let mut open_rect = None;
        #[cfg(test)]
        let mut cancel_rect = None;
        if let Some(d) = &mut self.colors_dlg {
            egui::Window::new("Cores do bordado")
                .open(&mut open)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.set_width(570.0);
                    ui.add(
                        egui::Label::new(format!(
                            "Arquivos {} não guardam as cores das linhas. Escolha a cor de cada parte, na ordem da costura.",
                            d.format.label()
                        ))
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(260.0, 220.0), Sense::hover());
                            let painter = ui.painter_at(rect);
                            draw_colors_preview(&painter, rect, &d.loaded.runs, &d.colors, th);
                            let total_pts: usize = d.loaded.runs.iter().map(|r| r.segs.iter().map(|s| s.len()).sum::<usize>()).sum();
                            let parts_txt = if d.loaded.runs.len() == 1 { "1 parte".to_string() } else { format!("{} partes", d.loaded.runs.len()) };
                            ui.label(RichText::new(format!("{} · {} pontos · {}", d.name, total_pts, parts_txt)).small().weak());
                        });
                        ui.add_space(8.0);
                        ui.vertical(|ui| {
                            ui.set_width(294.0);
                            egui::ScrollArea::vertical()
                                .id_salt("colors_dlg_list")
                                .max_height(220.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    for (k, r) in d.loaded.runs.iter().enumerate() {
                                        let col = d.colors.get(k).copied().unwrap_or(r.color);
                                        let pts: usize = r.segs.iter().map(|s| s.len()).sum();
                                        let picked = d.picking == Some(k);
                                        let row = ui.scope_builder(egui::UiBuilder::new().id_salt(("colors_row", k)).sense(Sense::click()), |ui| {
                                            egui::Frame::NONE
                                                .fill(if picked { th.row_sel } else { Color32::TRANSPARENT })
                                                .inner_margin(4)
                                                .corner_radius(3)
                                                .show(ui, |ui| {
                                                    ui.set_min_width((ui.available_width() - 8.0).max(0.0));
                                                    ui.horizontal(|ui| {
                                                        ui.add(egui::Label::new(RichText::new(format!("{}.", k + 1)).strong()).selectable(false));
                                                        let (sr, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), Sense::hover());
                                                        ui.painter().rect_filled(sr, 3.0, c32(col));
                                                        ui.painter().rect_stroke(sr, 3.0, Stroke::new(1.0, Color32::from_gray(130)), StrokeKind::Inside);
                                                        ui.add(egui::Label::new(threads::label(col)).selectable(false));
                                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                            let pts_txt = if pts == 1 { "1 ponto".to_string() } else { format!("{pts} pontos") };
                                                            ui.add(egui::Label::new(RichText::new(pts_txt).small().weak()).selectable(false));
                                                        });
                                                    });
                                                });
                                        });
                                        if row.response.on_hover_text("Clique para escolher a cor desta parte").clicked() {
                                            d.picking = if picked { None } else { Some(k) };
                                        }
                                    }
                                });
                        });
                    });
                    if let Some(idx) = d.picking {
                        if idx < d.colors.len() {
                            ui.add_space(4.0);
                            ui.separator();
                            let cur = d.colors[idx];
                            ui.label(RichText::new(format!("Cor da parte {} ({}):", idx + 1, threads::label(cur))).strong());
                            if let Some(res) = draw_chart_picker(ui, "colors_dlg_palette", cur, None) {
                                match res {
                                    Ok(c) => {
                                        d.colors[idx] = c;
                                        d.picking = None;
                                    }
                                    Err(e) => {
                                        pick_err = Some(e);
                                    }
                                }
                            }
                        } else {
                            d.picking = None;
                        }
                    }
                    if d.format == Format::Dst {
                        ui.add_space(6.0);
                        let mut jumps = d.cut_jumps;
                        let tip = "Quantos saltos seguidos no arquivo DST contam como corte de linha (3 na maioria das máquinas)";
                        ui.horizontal(|ui| {
                            ui.label("Saltos seguidos que valem um corte").on_hover_text(tip);
                            ui.add(egui::DragValue::new(&mut jumps).range(formats::CUT_JUMPS_RANGE.0..=formats::CUT_JUMPS_RANGE.1)).on_hover_text(tip);
                        });
                        if jumps != d.cut_jumps {
                            d.set_cut_jumps(jumps);
                        }
                    }
                    ui.add_space(4.0);
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cores sugeridas").on_hover_text("Volta para as cores sugeridas pelo programa").clicked() {
                            d.colors = (0..d.loaded.runs.len()).map(|k| formats::SUGGESTED[k % formats::SUGGESTED.len()]).collect();
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let r_cancel = ui.button("Cancelar");
                            #[cfg(test)]
                            {
                                cancel_rect = Some(r_cancel.rect);
                            }
                            if r_cancel.clicked() {
                                cancel = true;
                            }
                            let r_open = ui.button(RichText::new("Abrir").strong());
                            #[cfg(test)]
                            {
                                open_rect = Some(r_open.rect);
                            }
                            if r_open.clicked() {
                                confirm = true;
                            }
                        });
                    });
                });
        }
        #[cfg(test)]
        {
            self.colors_open_rect = open_rect;
            self.colors_cancel_rect = cancel_rect;
        }
        if let Some(e) = pick_err {
            self.status = e;
        }
        if confirm {
            if let Some(mut d) = self.colors_dlg.take() {
                formats::recolor(&mut d.loaded.runs, &d.colors);
                self.add_loaded(d.loaded, d.name, &d.path);
            }
        } else if cancel || !open {
            self.colors_dlg = None;
        }
    }

    // ------------------------------------------------------------ canvas

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        if self.fit_pending && rect.width() > 200.0 && rect.height() > 200.0 {
            self.rebuild();
            self.fit(rect);
            self.fit_pending = false;
        }
        // the window may still be settling its size during the first frames
        if self.fit_frames < 10 {
            self.fit_frames += 1;
            self.fit_pending = true;
        }
        let ctx = ui.ctx().clone();
        let hover = resp.hover_pos();
        self.cursor_mm = hover.map(|h| self.s2w(rect, h));
        if let Some(h) = hover {
            let (in_top, in_left) = (h.y < rect.min.y + RULER_PX, h.x < rect.min.x + RULER_PX);
            let guide = match &self.drag {
                Drag::RulerGuide { vertical, .. } => Some(*vertical),
                Drag::None if in_top != in_left => Some(in_left),
                Drag::None => self.guide_at(rect, h).map(|g| g.0),
                _ => None,
            };
            match guide {
                Some(true) => ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal),
                Some(false) => ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical),
                None if self.tool == Tool::Measure => ctx.set_cursor_icon(egui::CursorIcon::Crosshair),
                None => {}
            }
        }

        if let Some(h) = hover {
            let (scroll, zd) = ctx.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let mut f = zd;
            if scroll.abs() > 0.0 {
                f *= (scroll * 0.0025).exp();
            }
            if (f - 1.0).abs() > 1e-4 {
                let w = self.s2w(rect, h);
                self.zoom = (self.zoom * f).clamp(0.2, 120.0);
                let s = self.w2s(rect, w);
                self.pan += h - s;
            }
        }
        let middle = ctx.input(|i| i.pointer.middle_down());
        if (middle && resp.hovered()) || (self.tool == Tool::Pan && resp.dragged()) {
            self.pan += ctx.input(|i| i.pointer.delta());
        }
        if self.tool != Tool::Pan && !middle {
            self.canvas_input(&ctx, rect, &resp);
        }
        let painter = ui.painter_at(rect);
        self.draw(&painter, rect);
        self.canvas_rect = Some(rect);
        self.library_drop(&ctx, &painter, rect);

        // right button: pop-up menu of object commands
        let skip_menu = self.ctx_suppress;
        if self.ctx_suppress && !ctx.input(|i| i.pointer.any_down() || i.pointer.any_released()) {
            self.ctx_suppress = false;
        }
        if resp.secondary_clicked() && !skip_menu {
            if let Some(s) = resp.interact_pointer_pos().or(hover) {
                let q = self.s2w(rect, s);
                self.menu_at = Some(q);
                match self.tool {
                    // right-click takes back the last point while drawing
                    Tool::Pen => {
                        self.pen.pop();
                    }
                    // right-click on an orientation line deletes it
                    Tool::Guide => {
                        if !self.remove_guide_near(rect, s) {
                            self.status = "Botão direito sobre uma linha de orientação para apagá-la".into();
                        }
                    }
                    Tool::Nodes => {
                        if let Some((it, si, ni, _)) = self.hit_node(rect, s) {
                            self.node_sel = Some((it, si, ni));
                        } else if let Some(i) = self.hit_item(q) {
                            if !self.sel.contains(&i) {
                                self.sel = vec![i];
                                self.node_sel = None;
                            }
                        }
                    }
                    _ => {
                        // right-clicking an object selects it (and its group) first
                        match self.hit_item(q) {
                            Some(i) if !self.sel.contains(&i) => self.sel = self.members(i),
                            Some(_) => {}
                            None => {
                                let b = self.sel_bbox();
                                let inside = b.is_valid() && q.x >= b.min.x && q.x <= b.max.x && q.y >= b.min.y && q.y <= b.max.y;
                                if !inside {
                                    self.sel.clear();
                                }
                            }
                        }
                    }
                }
            }
        }
        if !skip_menu && self.tool != Tool::Pen && self.tool != Tool::Guide {
            resp.context_menu(|ui| self.context_menu(ui));
        }
    }

    fn context_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(220.0);
        let has = !self.sel.is_empty();
        let many = self.sel_units().len() >= 2;
        let shapes = !self.selected_shapes().is_empty();
        let multi_color = self.sel.iter().any(|&i| matches!(self.items.get(i).map(|x| &x.body), Some(Body::Stitches(r)) if r.len() > 1));
        let grouped = self.sel.iter().any(|&i| self.items.get(i).map_or(false, |x| x.group.is_some()));
        let cmd = |ui: &mut egui::Ui, on: bool, label: &str, keys: &str| -> bool {
            let b = egui::Button::new(label).shortcut_text(keys);
            let r = ui.add_enabled(on, b);
            if r.clicked() {
                ui.close();
                true
            } else {
                false
            }
        };
        if self.tool == Tool::Nodes && self.node_sel.is_some() {
            if cmd(ui, true, "Excluir ponto", &self.shortcut_text(Action::Delete)) {
                self.delete_node();
            }
            ui.separator();
        }
        if cmd(ui, has, "✂ Recortar", &self.shortcut_text(Action::Cut)) {
            self.run_action(Action::Cut);
        }
        if cmd(ui, has, "🗐 Copiar", &self.shortcut_text(Action::Copy)) {
            self.run_action(Action::Copy);
        }
        if cmd(ui, has, "📑 Duplicar", &self.shortcut_text(Action::Duplicate)) {
            self.run_action(Action::Duplicate);
        }
        let paste_btn = egui::Button::new("📋 Colar aqui").shortcut_text(self.shortcut_text(Action::Paste));
        if ui.add(paste_btn).on_hover_text("Cola objetos copiados ou uma imagem da área de transferência").clicked() {
            let at = self.menu_at;
            self.paste_action(at);
            ui.close();
        }
        let attr_src = self.clipboard.iter().any(|it| matches!(it.body, Body::Shape(_)));
        if cmd(ui, attr_src && shapes, "🖌 Colar atributos", "") {
            self.paste_attributes();
        }
        if cmd(ui, has, "🗑 Excluir", &self.shortcut_text(Action::Delete)) {
            self.delete_selected();
        }
        ui.separator();
        ui.add_enabled_ui(has, |ui| {
            ui.menu_button("↔ Espelhar", |ui| {
                if ui.button("Horizontal").clicked() {
                    let c = self.sel_bbox().center();
                    self.transform_selected(Affine::scale_about(c, -1.0, 1.0));
                    ui.close();
                }
                if ui.button("Vertical").clicked() {
                    let c = self.sel_bbox().center();
                    self.transform_selected(Affine::scale_about(c, 1.0, -1.0));
                    ui.close();
                }
            });
            ui.menu_button("↻ Girar", |ui| {
                for (label, deg) in [("90° à direita", 90.0f64), ("90° à esquerda", -90.0), ("180°", 180.0), ("45° à direita", 45.0), ("45° à esquerda", -45.0)] {
                    if ui.button(label).clicked() {
                        let c = self.sel_bbox().center();
                        self.transform_selected(Affine::rotate_about(c, deg.to_radians()));
                        ui.close();
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut self.rot_deg).range(-360.0..=360.0).speed(1.0).suffix(" °")).on_hover_text("Ângulo digitado; positivo gira no sentido do relógio");
                    if ui.button("Girar").clicked() && self.rot_deg.abs() > 1e-9 {
                        let c = self.sel_bbox().center();
                        self.transform_selected(Affine::rotate_about(c, self.rot_deg.to_radians()));
                        self.status = format!("Girado {:.1}°", self.rot_deg);
                        ui.close();
                    }
                });
            });
        });
        ui.add_enabled_ui(has, |ui| {
            ui.menu_button("▦ Organizar", |ui| {
                if ui.button("⬤ Unir").clicked() {
                    self.weld_sel();
                    ui.close();
                }
                if ui.button("◐ Interseção").clicked() {
                    self.intersect_sel();
                    ui.close();
                }
                if ui.button("✂ Remover sobreposição").clicked() {
                    self.remove_overlap_sel();
                    ui.close();
                }
                if ui.button("◌ Região → linha").clicked() {
                    self.region_to_line_sel();
                    ui.close();
                }
                if ui.button("☰ Linhas paralelas…").clicked() {
                    self.open_arrange(ArrKind::Offset);
                    ui.close();
                }
                ui.separator();
                for k in [ArrKind::Mirror, ArrKind::Line, ArrKind::Grid, ArrKind::Circle, ArrKind::Floral] {
                    if ui.button(format!("{}…", k.title())).clicked() {
                        self.open_arrange(k);
                        ui.close();
                    }
                }
            });
        });
        if cmd(ui, has, "🔒 Travar", "") {
            let s = self.sel.clone();
            self.set_lock(s, true);
        }
        if cmd(ui, has, "🎯 Centralizar no bastidor", &self.shortcut_text(Action::Center)) {
            self.run_action(Action::Center);
        }
        ui.add_enabled_ui(many, |ui| {
            ui.menu_button("⫼ Alinhar", |ui| {
                for (label, how) in [("Esquerda", 0u8), ("Centro", 1), ("Direita", 2), ("Topo", 3), ("Meio", 4), ("Base", 5)] {
                    if ui.button(label).clicked() {
                        self.align(how);
                        ui.close();
                    }
                }
            });
        });
        ui.separator();
        if cmd(ui, self.sel.len() >= 2, "▣ Agrupar", &self.shortcut_text(Action::Group)) {
            self.run_action(Action::Group);
        }
        if cmd(ui, grouped || multi_color, "⬚ Desagrupar", &self.shortcut_text(Action::Ungroup)) {
            self.run_action(Action::Ungroup);
        }
        if cmd(ui, multi_color, "🎨 Dividir pontos por cor", "") {
            self.divide_by_color();
        }
        if cmd(ui, shapes, "✂ Separar objetos", "") {
            self.break_apart();
        }
        if cmd(ui, self.selected_shapes().len() >= 2, "🔗 Juntar objetos", "") {
            self.combine();
        }
        if cmd(ui, shapes, "Converter em pontos", "") {
            self.convert_to_stitches();
        }
        ui.separator();
        ui.add_enabled_ui(has, |ui| {
            ui.menu_button("☰ Ordem de costura", |ui| {
                for (label, how) in [("Costurar primeiro", 0u8), ("Costurar antes", 1), ("Costurar depois", 2), ("Costurar por último", 3)] {
                    if ui.button(label).clicked() {
                        self.order_move(how);
                        ui.close();
                    }
                }
            });
        });
        if cmd(ui, shapes, "🖊 Atributos de costura…", "") {
            self.side = Side::Sewing;
            self.reveal_panel(WhichPanel::Side);
        }
        if cmd(ui, !self.items.is_empty(), "Selecionar tudo", &self.shortcut_text(Action::SelectAll)) {
            self.run_action(Action::SelectAll);
        }
    }

    fn select_click(&mut self, q: P, add: bool) {
        match self.hit_item(q) {
            Some(i) => {
                let m = self.members(i);
                if add {
                    if self.sel.contains(&i) {
                        self.sel.retain(|x| !m.contains(x));
                    } else {
                        self.sel.extend(m);
                    }
                } else {
                    self.sel = m;
                }
            }
            None => {
                if !add {
                    self.sel.clear();
                }
            }
        }
        self.run_pick = 0;
    }

    fn canvas_input(&mut self, ctx: &egui::Context, rect: Rect, resp: &egui::Response) {
        let mods = ctx.input(|i| i.modifiers);
        let add = mods.shift || mods.command;
        let press = ctx.input(|i| i.pointer.press_origin());
        let cur_s = resp.interact_pointer_pos().or(resp.hover_pos());
        let cur = cur_s.map(|s| self.s2w(rect, s));

        // a guide line: pulled from a ruler, or grabbed to move it
        if resp.drag_started_by(egui::PointerButton::Primary) {
            if let Some(d) = press.and_then(|ps| self.guide_grab(rect, ps)) {
                self.drag = d;
            }
        }
        let guide_drag = matches!(self.drag, Drag::RulerGuide { .. });
        if !guide_drag {
            self.tool_input(rect, resp, mods, add, press, cur_s, cur);
        }
        if let (Drag::RulerGuide { vertical, remove, .. }, Some(s)) = (&mut self.drag, cur_s) {
            *remove = if *vertical { s.x < rect.min.x + RULER_PX } else { s.y < rect.min.y + RULER_PX };
        }
        self.drag_input(ctx, resp, mods, add, cur);
    }

    /// What pressing, clicking or starting a drag on the canvas does with the current tool.
    #[allow(clippy::too_many_arguments)]
    fn tool_input(&mut self, rect: Rect, resp: &egui::Response, mods: egui::Modifiers, add: bool, press: Option<Pos2>, cur_s: Option<Pos2>, cur: Option<P>) {
        match self.tool {
            Tool::Measure => {
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some(ps) = press {
                        let q = self.measure_point(rect, self.s2w(rect, ps));
                        self.measure = None;
                        self.drag = Drag::Measure { start: q, cur: q };
                    }
                }
            }
            Tool::Select => {
                if resp.double_clicked() {
                    if let Some(i) = cur.and_then(|q| self.hit_item(q)) {
                        self.sel = vec![i];
                        if matches!(self.items[i].body, Body::Shape(_)) {
                            self.tool = Tool::Nodes;
                        }
                    }
                } else if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some(ps) = press {
                        self.start_select_drag(rect, ps, mods);
                    }
                } else if resp.clicked() {
                    if let Some(q) = cur {
                        self.select_click(q, add);
                    }
                }
            }
            Tool::Nodes => {
                if resp.double_clicked() {
                    if let Some(q) = cur {
                        if !self.insert_node_at(q) {
                            if let Some(i) = self.hit_item(q) {
                                self.sel = vec![i];
                            }
                        }
                    }
                } else if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some(ps) = press {
                        match self.hit_node(rect, ps) {
                            // dragging one of several picked points moves them all
                            Some((it, si, ni, 0)) if self.nodes_sel.len() > 1 && self.nodes_sel.contains(&(it, si, ni)) => {
                                let orig: Vec<((usize, usize, usize), Node)> = self
                                    .nodes_sel
                                    .iter()
                                    .filter_map(|&(a, b, c)| match self.items.get(a).map(|x| &x.body) {
                                        Some(Body::Shape(sh)) => sh.paths.get(b).and_then(|s| s.nodes.get(c)).map(|n| ((a, b, c), *n)),
                                        _ => None,
                                    })
                                    .collect();
                                self.checkpoint();
                                self.node_sel = Some((it, si, ni));
                                self.drag = Drag::Nodes { start: self.s2w(rect, ps), orig };
                            }
                            Some((it, si, ni, part)) => {
                                self.checkpoint();
                                self.node_sel = Some((it, si, ni));
                                self.nodes_sel = vec![(it, si, ni)];
                                self.drag = Drag::Node { item: it, sub: si, node: ni, part };
                            }
                            None => {
                                let pw = self.s2w(rect, ps);
                                self.drag = if self.lasso { Drag::Lasso { pts: vec![pw], nodes: true } } else { Drag::NodeBox { start: pw, cur: pw } };
                            }
                        }
                    }
                } else if resp.clicked() {
                    if let Some(s) = cur_s {
                        if let Some((it, si, ni, _)) = self.hit_node(rect, s) {
                            let key = (it, si, ni);
                            if add {
                                if let Some(pos) = self.nodes_sel.iter().position(|x| *x == key) {
                                    self.nodes_sel.remove(pos);
                                } else {
                                    if self.nodes_sel.is_empty() {
                                        self.nodes_sel.extend(self.node_sel);
                                    }
                                    self.nodes_sel.push(key);
                                }
                            } else {
                                self.nodes_sel = vec![key];
                            }
                            self.node_sel = Some(key);
                        } else if let Some(i) = cur.and_then(|q| self.hit_item(q)) {
                            if add {
                                if !self.sel.contains(&i) {
                                    self.sel.push(i);
                                }
                            } else {
                                self.sel = vec![i];
                                self.nodes_sel.clear();
                            }
                            self.node_sel = None;
                        } else {
                            self.node_sel = None;
                            self.nodes_sel.clear();
                        }
                    }
                }
            }
            Tool::Pencil => {
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some(ps) = press {
                        self.drag = Drag::Pencil { pts: vec![self.s2w(rect, ps)] };
                    }
                }
            }
            Tool::Rect | Tool::Ellipse | Tool::Arc => {
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some(ps) = press {
                        let q = self.snap_pt(self.s2w(rect, ps));
                        self.drag = Drag::NewShape { start: q, cur: q };
                    }
                }
            }
            Tool::Pen => {
                if resp.double_clicked() {
                    self.finish_pen(false);
                } else if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some(ps) = press {
                        let q = self.snap_pt(self.s2w(rect, ps));
                        self.pen.push(Node::corner(q));
                        self.drag = Drag::PenHandle;
                    }
                } else if resp.clicked() {
                    if let Some(q) = cur {
                        let q = self.snap_pt(q);
                        if self.pen.len() >= 3 && self.w2s(rect, self.pen[0].p).distance(self.w2s(rect, q)) < 8.0 {
                            self.finish_pen(true);
                        } else {
                            self.pen.push(Node::corner(q));
                        }
                    }
                }
            }
            Tool::Knife => {
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some(ps) = press {
                        let q = self.s2w(rect, ps);
                        self.drag = Drag::Knife { start: q, cur: q };
                    }
                }
            }
            Tool::Guide => {
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some(ps) = press {
                        let q = self.s2w(rect, ps);
                        // grabbing an end of the picked line moves that end
                        let grab = self.guide_ok(self.guide_sel).and_then(|(i, k)| {
                            let Body::Shape(sh) = &self.items[i].body else { return None };
                            let g = sh.guides[k];
                            (0..2).find(|&e| self.w2s(rect, g[e]).distance(ps) < 9.0).map(|e| (i, k, e, g))
                        });
                        self.drag = match grab {
                            Some((item, k, end, line)) => Drag::GuideEnd { item, k, end, line },
                            None => Drag::Guide { start: q, cur: q },
                        };
                    }
                } else if resp.clicked() {
                    if let Some(s) = cur_s {
                        if let Some((i, k, _)) = self.guide_near(rect, s) {
                            self.guide_sel = Some((i, k));
                            self.status = format!("Linha {} selecionada: Delete apaga, arraste uma ponta para mudar o ângulo, Esc tira a seleção", k + 1);
                        } else {
                            self.guide_sel = None;
                            if let Some(i) = self.hit_item(self.s2w(rect, s)) {
                                self.sel = vec![i];
                            }
                        }
                    }
                }
            }
            Tool::Text => {
                if resp.clicked() {
                    if let Some(q) = cur {
                        self.place_text(q);
                        self.tool = Tool::Select;
                    }
                }
            }
            Tool::Pan => {}
        }
    }

    /// Following and finishing a drag on the canvas.
    fn drag_input(&mut self, ctx: &egui::Context, resp: &egui::Response, mods: egui::Modifiers, add: bool, cur: Option<P>) {
        if resp.dragged() {
            if let Some(q) = cur {
                // a measured end sticks to outline points near the pointer
                let q = match (&self.drag, self.canvas_rect) {
                    (Drag::Measure { .. }, Some(rect)) if !mods.shift => self.measure_point(rect, q),
                    _ => q,
                };
                self.drag_update(q, mods);
            }
        }
        // dropping a moved object with the right button (or Ctrl) held leaves
        // the original where it was and puts a copy at the drop point
        let copy_now = matches!(self.drag, Drag::Move { .. }) && (ctx.input(|i| i.pointer.secondary_down()) || mods.command);
        if copy_now && !self.copy_hint {
            self.status = "Solte para criar uma cópia aqui (o original fica no lugar)".into();
        }
        self.copy_hint = copy_now;
        if resp.drag_stopped() {
            self.drag_end(add, copy_now);
            self.copy_hint = false;
        }
    }

    /// A guide-line drag starting at screen point `ps`: a new line pulled from
    /// a ruler, or an existing one under the pointer (selection handles win).
    fn guide_grab(&self, rect: Rect, ps: Pos2) -> Option<Drag> {
        let in_top = ps.y < rect.min.y + RULER_PX;
        let in_left = ps.x < rect.min.x + RULER_PX;
        if in_top && in_left {
            return None;
        }
        let q = self.s2w(rect, ps);
        if in_top {
            return Some(Drag::RulerGuide { vertical: false, idx: None, pos: q.y, remove: true });
        }
        if in_left {
            return Some(Drag::RulerGuide { vertical: true, idx: None, pos: q.x, remove: true });
        }
        let (vertical, idx) = self.guide_at(rect, ps)?;
        if self.tool == Tool::Select {
            let b = self.sel_bbox();
            if b.is_valid() && self.handles(rect, &b).iter().any(|h| h.distance(ps) < 7.0) {
                return None;
            }
        }
        let pos = if vertical { self.guides.x[idx] } else { self.guides.y[idx] };
        Some(Drag::RulerGuide { vertical, idx: Some(idx), pos, remove: false })
    }

    /// The guide line under screen point `ps` (vertical?, index).
    fn guide_at(&self, rect: Rect, ps: Pos2) -> Option<(bool, usize)> {
        // only the Select tool moves guides: drawing tools start on them (they snap there)
        if !self.show_guides || self.tool != Tool::Select {
            return None;
        }
        let near = |d: f32| d.abs() <= GUIDE_GRAB_PX;
        let v = self.guides.x.iter().position(|&x| near(self.w2s(rect, p(x, 0.0)).x - ps.x)).map(|i| (true, i));
        v.or_else(|| self.guides.y.iter().position(|&y| near(self.w2s(rect, p(0.0, y)).y - ps.y)).map(|i| (false, i)))
    }

    fn drop_guide(&mut self, vertical: bool, idx: Option<usize>, pos: f64, remove: bool) {
        let list = if vertical { &mut self.guides.x } else { &mut self.guides.y };
        match (idx, remove) {
            (Some(i), true) => {
                if i < list.len() {
                    list.remove(i);
                    self.edits += 1;
                }
                self.status = "Linha-guia apagada".into();
            }
            (None, true) => {}
            (Some(i), false) => {
                if let Some(v) = list.get_mut(i) {
                    if (*v - pos).abs() > 1e-9 {
                        *v = pos;
                        self.edits += 1;
                    }
                }
                self.status = format!("Linha-guia em {}", self.units.fmt(pos));
            }
            (None, false) => {
                if list.len() >= 100 {
                    self.status = "Limite de 100 linhas-guia".into();
                    return;
                }
                list.push(pos);
                self.edits += 1;
                self.show_guides = true;
                self.status = format!("Linha-guia {} em {}: os objetos encostam nela; arraste-a de volta para a régua para apagar", if vertical { "vertical" } else { "horizontal" }, self.units.fmt(pos));
            }
        }
    }

    /// Put moved objects back and add copies where they were dropped.
    fn drop_copy(&mut self, orig: Vec<(usize, Item)>) {
        let mut copies: Vec<Item> = Vec::new();
        for (i, it) in orig {
            if i < self.items.len() {
                copies.push(std::mem::replace(&mut self.items[i], it));
            }
        }
        self.regroup(&mut copies);
        let start = self.items.len();
        let n = copies.len();
        self.items.extend(copies);
        self.sel = (start..self.items.len()).collect();
        self.status = format!("{n} cópia(s) criada(s)");
        self.ctx_suppress = true;
        self.changed();
    }

    fn start_select_drag(&mut self, rect: Rect, ps: Pos2, mods: egui::Modifiers) {
        let pw = self.s2w(rect, ps);
        let b = self.sel_bbox();
        if b.is_valid() {
            let hs = self.handles(rect, &b);
            if let Some(hi) = hs.iter().position(|h| h.distance(ps) < 7.0) {
                let orig: Vec<(usize, Item)> = self.sel.iter().map(|&i| (i, self.items[i].clone())).collect();
                self.checkpoint();
                self.drag = if hi == 8 {
                    let c = b.center();
                    Drag::Rotate { center: c, a0: (pw.y - c.y).atan2(pw.x - c.x), orig }
                } else {
                    Drag::Scale { handle: hi, bbox: b, orig }
                };
                return;
            }
        }
        if let Some(i) = self.hit_item(pw) {
            if !self.sel.contains(&i) {
                let m = self.members(i);
                if mods.shift || mods.command {
                    self.sel.extend(m);
                } else {
                    self.sel = m;
                }
            }
            let orig: Vec<(usize, Item)> = self.sel.iter().map(|&i| (i, self.items[i].clone())).collect();
            self.checkpoint();
            self.drag = Drag::Move { start: pw, orig, bbox: self.sel_bbox() };
            return;
        }
        let on_template = self.template.as_ref().map_or(false, |t| {
            let h = t.width_mm * t.aspect;
            t.visible && mods.alt && (pw.x - t.center.x).abs() < t.width_mm / 2.0 && (pw.y - t.center.y).abs() < h / 2.0
        });
        self.drag = if on_template {
            Drag::Template { start: pw, orig: self.template.as_ref().unwrap().center }
        } else if self.lasso {
            Drag::Lasso { pts: vec![pw], nodes: false }
        } else {
            Drag::Box { start: pw, cur: pw }
        };
    }

    fn drag_update(&mut self, q: P, mods: egui::Modifiers) {
        let snap = self.snap;
        let g = self.grid_mm / 2.0;
        let gsnap = self.guide_snap();
        let snapf = |q: P| measure::snap_point(q, snap.then_some(g), gsnap.as_ref());
        let units = self.units;
        let mut status = None;
        match &mut self.drag {
            Drag::RulerGuide { vertical, pos, .. } => {
                let v = if *vertical { q.x } else { q.y };
                *pos = if snap { (v / g).round() * g } else { (v * 10.0).round() / 10.0 };
                status = Some(format!("Linha-guia {} em {} — solte sobre a régua para apagá-la", if *vertical { "vertical" } else { "horizontal" }, units.fmt(*pos)));
            }
            Drag::Measure { start, cur: c } => {
                let mut q = q;
                if mods.shift {
                    let d = q - *start;
                    let step = ANGLE_SNAP.to_radians();
                    let a = (d.y.atan2(d.x) / step).round() * step;
                    q = *start + p(a.cos(), a.sin()) * d.len();
                }
                *c = q;
                let (d, a) = measure::measure(*start, q);
                status = Some(format!("Medida: {} a {:.1}°{}", units.fmt(d), a, if mods.shift { "" } else { " — Shift: de 15 em 15°" }));
            }
            Drag::Move { start, orig, bbox } => {
                let bmin = &bbox.min;
                let mut d = q - *start;
                // Shift: only across or only up/down, whichever is bigger
                if mods.shift {
                    if d.x.abs() >= d.y.abs() {
                        d.y = 0.0;
                        status = Some("Movendo só na horizontal (Shift)".to_string());
                    } else {
                        d.x = 0.0;
                        status = Some("Movendo só na vertical (Shift)".to_string());
                    }
                }
                if snap {
                    let gs = p((bmin.x + d.x) / g, (bmin.y + d.y) / g);
                    let s = p(gs.x.round() * g, gs.y.round() * g) - *bmin;
                    d = p(if d.x == 0.0 { 0.0 } else { s.x }, if d.y == 0.0 { 0.0 } else { s.y });
                }
                // an edge or the middle of the selection touches a nearby guide line
                if let Some((gl, tol)) = &gsnap {
                    let mut hit = false;
                    if !(mods.shift && d.x == 0.0) {
                        if let Some(s) = measure::snap_span(bbox.min.x + d.x, bbox.max.x + d.x, &gl.x, *tol) {
                            d.x += s;
                            hit = true;
                        }
                    }
                    if !(mods.shift && d.y == 0.0) {
                        if let Some(s) = measure::snap_span(bbox.min.y + d.y, bbox.max.y + d.y, &gl.y, *tol) {
                            d.y += s;
                            hit = true;
                        }
                    }
                    if hit && status.is_none() {
                        status = Some("Encostado na linha-guia".to_string());
                    }
                }
                let t = Affine::translate(d.x, d.y);
                for (i, it) in orig.iter() {
                    let mut n = it.clone();
                    n.transform(&t);
                    self.items[*i] = n;
                }
                self.dirty = true;
            }
            Drag::Scale { handle, bbox, orig } => {
                let b = *bbox;
                let (hx, hy) = match *handle {
                    0 => (b.min.x, b.min.y),
                    1 => (b.center().x, b.min.y),
                    2 => (b.max.x, b.min.y),
                    3 => (b.max.x, b.center().y),
                    4 => (b.max.x, b.max.y),
                    5 => (b.center().x, b.max.y),
                    6 => (b.min.x, b.max.y),
                    _ => (b.min.x, b.center().y),
                };
                let anchor = p(b.min.x + b.max.x - hx, b.min.y + b.max.y - hy);
                let fx = if (hx - anchor.x).abs() > 1e-6 { (q.x - anchor.x) / (hx - anchor.x) } else { 1.0 };
                let fy = if (hy - anchor.y).abs() > 1e-6 { (q.y - anchor.y) / (hy - anchor.y) } else { 1.0 };
                let clampf = |f: f64| if f.abs() < 0.02 { 0.02f64.copysign(f) } else { f };
                let (sx, sy) = match *handle {
                    1 | 5 => (1.0, clampf(fy)),
                    3 | 7 => (clampf(fx), 1.0),
                    _ if mods.shift => (clampf(fx), clampf(fy)),
                    _ => {
                        let s = clampf(if fx.abs() > fy.abs() { fx } else { fy });
                        (s, s)
                    }
                };
                let t = Affine::scale_about(anchor, sx, sy);
                for (i, it) in orig.iter() {
                    let mut n = it.clone();
                    n.transform(&t);
                    self.items[*i] = n;
                }
                status = Some(format!("Tamanho {} × {}", units.num(b.w() * sx.abs()), units.fmt(b.h() * sy.abs())));
                self.dirty = true;
            }
            Drag::Rotate { center, a0, orig } => {
                let mut a = (q.y - center.y).atan2(q.x - center.x) - *a0;
                if mods.shift {
                    let step = 15f64.to_radians();
                    a = (a / step).round() * step;
                }
                let t = Affine::rotate_about(*center, a);
                for (i, it) in orig.iter() {
                    let mut n = it.clone();
                    n.transform(&t);
                    self.items[*i] = n;
                }
                status = Some(format!("Rotação {:.0}°", a.to_degrees()));
                self.dirty = true;
            }
            Drag::Box { cur: c, .. } | Drag::NodeBox { cur: c, .. } => *c = q,
            Drag::Lasso { pts, .. } => {
                if pts.last().map_or(true, |l| l.dist(q) > 0.3) {
                    pts.push(q);
                }
            }
            Drag::Nodes { start, orig } => {
                let mut d = q - *start;
                if mods.shift {
                    if d.x.abs() >= d.y.abs() {
                        d.y = 0.0;
                    } else {
                        d.x = 0.0;
                    }
                }
                for ((it, si, ni), n0) in orig.iter() {
                    if let Some(Body::Shape(sh)) = self.items.get_mut(*it).map(|i| &mut i.body) {
                        if let Some(n) = sh.paths.get_mut(*si).and_then(|s| s.nodes.get_mut(*ni)) {
                            n.p = n0.p + d;
                            n.cin = n0.cin + d;
                            n.cout = n0.cout + d;
                        }
                    }
                }
                let items: std::collections::BTreeSet<usize> = orig.iter().map(|x| x.0 .0).collect();
                for it in items {
                    if let Some(i) = self.items.get_mut(it) {
                        i.touch();
                    }
                }
                status = Some(format!("{} pontos: {}{}, {}{}", orig.len(), if d.x >= 0.0 { "+" } else { "" }, units.num(d.x), if d.y >= 0.0 { "+" } else { "" }, units.fmt(d.y)));
                self.dirty = true;
            }
            Drag::Template { start, orig } => {
                let d = q - *start;
                if let Some(t) = &mut self.template {
                    t.center = *orig + d;
                }
            }
            Drag::Node { item, sub, node, part } => {
                let q = snapf(q);
                if let Some(Body::Shape(sh)) = self.items.get_mut(*item).map(|i| &mut i.body) {
                    if let Some(n) = sh.paths.get_mut(*sub).and_then(|s| s.nodes.get_mut(*node)) {
                        match part {
                            0 => {
                                let d = q - n.p;
                                n.p = q;
                                n.cin = n.cin + d;
                                n.cout = n.cout + d;
                            }
                            1 => {
                                n.cin = q;
                                if !mods.alt && n.has_out() {
                                    let l = n.cout.dist(n.p);
                                    n.cout = n.p + (n.p - q).norm() * l;
                                }
                            }
                            _ => {
                                n.cout = q;
                                if !mods.alt && n.has_in() {
                                    let l = n.cin.dist(n.p);
                                    n.cin = n.p + (n.p - q).norm() * l;
                                }
                            }
                        }
                    }
                }
                if let Some(i) = self.items.get_mut(*item) {
                    i.touch();
                }
                self.dirty = true;
            }
            Drag::NewShape { start, cur: c } => {
                let mut q = snapf(q);
                // Shift: a square / circle (equal width and height)
                if mods.shift {
                    let d = q - *start;
                    let s = d.x.abs().max(d.y.abs());
                    q = *start + p(s.copysign(if d.x == 0.0 { 1.0 } else { d.x }), s.copysign(if d.y == 0.0 { 1.0 } else { d.y }));
                }
                *c = q;
                status = Some(format!("{} × {}{}", units.num((q.x - start.x).abs()), units.fmt((q.y - start.y).abs()), if mods.shift { " (Shift: lados iguais)" } else { " — Shift: lados iguais" }));
            }
            Drag::Pencil { pts } => {
                if pts.last().map_or(true, |l| l.dist(q) > 0.15) {
                    pts.push(q);
                }
            }
            Drag::Guide { start, cur: c } => {
                let mut q = q;
                if mods.shift {
                    // 15° steps
                    let d = q - *start;
                    let step = 15f64.to_radians();
                    let a = (d.y.atan2(d.x) / step).round() * step;
                    q = *start + p(a.cos(), a.sin()) * d.len();
                }
                *c = q;
                status = Some(format!("Linha a {:.0}°", crate::guided::guide_angle(&[*start, q])));
            }
            Drag::Knife { start, cur: c } => {
                let mut q = q;
                if mods.shift {
                    let d = q - *start;
                    let step = 15f64.to_radians();
                    let a = (d.y.atan2(d.x) / step).round() * step;
                    q = *start + p(a.cos(), a.sin()) * d.len();
                }
                *c = q;
                status = Some(format!("Faca: {:.1} mm a {:.0}° — solte para cortar", start.dist(q), crate::guided::guide_angle(&[*start, q])));
            }
            Drag::GuideEnd { end, line, .. } => {
                let mut q = q;
                let other = line[1 - *end];
                if mods.shift {
                    let d = q - other;
                    let step = 15f64.to_radians();
                    let a = (d.y.atan2(d.x) / step).round() * step;
                    q = other + p(a.cos(), a.sin()) * d.len();
                }
                line[*end] = q;
                status = Some(format!("Linha a {:.0}°", crate::guided::guide_angle(line)));
            }
            Drag::PenHandle => {
                if let Some(n) = self.pen.last_mut() {
                    let d = q - n.p;
                    if d.len() > 0.3 {
                        n.cout = n.p + d;
                        n.cin = n.p - d;
                    }
                }
            }
            Drag::None => {}
        }
        if let Some(s) = status {
            self.status = s;
        }
    }

    fn drag_end(&mut self, add: bool, copy: bool) {
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Move { orig, .. } if copy => self.drop_copy(orig),
            Drag::Guide { start, cur } => self.add_guide(start, cur),
            Drag::Knife { start, cur } => self.knife_cut(start, cur),
            Drag::GuideEnd { item, k, line, .. } => self.finish_guide_end(item, k, line),
            Drag::Box { start, cur } => {
                let mut b = BBox::empty();
                b.add(start);
                b.add(cur);
                let hits: Vec<usize> = (0..self.items.len()).filter(|&i| self.items[i].visible && self.items[i].bbox().intersects(&b)).collect();
                if add {
                    for h in hits {
                        if !self.sel.contains(&h) {
                            self.sel.push(h);
                        }
                    }
                } else {
                    self.sel = hits;
                }
                self.expand_groups();
            }
            Drag::Lasso { pts, nodes: false } => {
                if pts.len() < 3 {
                    return;
                }
                let hits = lasso_hits(&self.items, &pts);
                if add {
                    for h in hits {
                        if !self.sel.contains(&h) {
                            self.sel.push(h);
                        }
                    }
                } else {
                    self.sel = hits;
                }
                self.expand_groups();
                self.status = format!("{} objeto(s) no laço", self.sel.len());
            }
            Drag::Lasso { pts, nodes: true } => {
                if pts.len() >= 3 {
                    self.pick_nodes(|q| in_lasso(q, &pts), add);
                }
            }
            Drag::NodeBox { start, cur } => {
                let mut b = BBox::empty();
                b.add(start);
                b.add(cur);
                self.pick_nodes(|q| q.x >= b.min.x && q.x <= b.max.x && q.y >= b.min.y && q.y <= b.max.y, add);
            }
            Drag::Nodes { .. } => self.changed(),
            Drag::NewShape { start, cur } => {
                if start.dist(cur) > 1.0 {
                    let (shape, name) = self.new_shape(start, cur);
                    self.checkpoint();
                    self.items.push(Item::shape(format!("{name} {}", self.items.len() + 1), shape));
                    self.sel = vec![self.items.len() - 1];
                    self.changed();
                }
            }
            Drag::Pencil { pts } => self.finish_pencil(&pts),
            Drag::RulerGuide { vertical, idx, pos, remove } => self.drop_guide(vertical, idx, pos, remove),
            Drag::Measure { start, cur } => {
                if start.dist(cur) > 1e-6 {
                    self.measure = Some((start, cur));
                    let (d, a) = measure::measure(start, cur);
                    self.status = format!("Medida: {} a {:.1}° (Δx {}, Δy {}) — Esc apaga", self.units.fmt(d), a, self.units.num(cur.x - start.x), self.units.num(cur.y - start.y));
                }
            }
            Drag::Move { .. } | Drag::Scale { .. } | Drag::Rotate { .. } | Drag::Node { .. } => self.changed(),
            _ => {}
        }
    }

    fn draw(&self, painter: &egui::Painter, rect: Rect) {
        let z = self.zoom;
        let hw = self.hoop.w / 2.0;
        let hh = self.hoop.h / 2.0;
        let th = self.theme();
        let page = Rect::from_two_pos(self.w2s(rect, p(-hw, -hh)), self.w2s(rect, p(hw, hh)));
        painter.rect_filled(page.translate(egui::vec2(3.0, 3.0)), 0.0, th.shadow);
        painter.rect_filled(page, 0.0, th.fabric);
        if self.show_grid && self.grid_lines {
            // lines, every fifth stronger, clipped to the hoop
            let g = self.grid_mm;
            if g as f32 * z > 6.0 {
                let mut k = 1;
                while k as f64 * g <= hw.max(hh) + 1e-6 {
                    let v = k as f64 * g;
                    let col = if k % 5 == 0 { th.grid_major } else { th.grid_line };
                    let st = Stroke::new(1.0, col);
                    for sgn in [1.0, -1.0] {
                        if v <= hw + 1e-6 {
                            painter.line_segment([self.w2s(rect, p(sgn * v, -hh)), self.w2s(rect, p(sgn * v, hh))], st);
                        }
                        if v <= hh + 1e-6 {
                            painter.line_segment([self.w2s(rect, p(-hw, sgn * v)), self.w2s(rect, p(hw, sgn * v))], st);
                        }
                    }
                    k += 1;
                }
            }
        }
        if self.show_grid {
            let g = self.grid_mm;
            let dot = th.grid;
            if g as f32 * z > 6.0 && !self.grid_lines {
                let mut x = 0.0;
                while x <= hw + 1e-6 {
                    let mut y = 0.0;
                    while y <= hh + 1e-6 {
                        for (sx, sy) in [(x, y), (-x, y), (x, -y), (-x, -y)] {
                            painter.circle_filled(self.w2s(rect, p(sx, sy)), 1.0, dot);
                        }
                        y += g;
                    }
                    x += g;
                }
            }
            // the centre lines of the hoop, stronger than the grid
            let axis = Stroke::new(1.5, th.axis);
            painter.line_segment([self.w2s(rect, p(-hw, 0.0)), self.w2s(rect, p(hw, 0.0))], axis);
            painter.line_segment([self.w2s(rect, p(0.0, -hh)), self.w2s(rect, p(0.0, hh))], axis);
        }
        painter.rect_stroke(page, 0.0, Stroke::new(1.0, th.border), StrokeKind::Outside);

        let tpl_above = self.template.as_ref().is_some_and(|t| t.above);
        if !tpl_above {
            self.draw_template(painter, rect);
        }

        if self.show_stitches {
            self.draw_stitches(painter, rect);
        }

        if tpl_above {
            self.draw_template(painter, rect);
        }

        for (i, it) in self.items.iter().enumerate() {
            if !it.visible {
                continue;
            }
            let selected = self.sel.contains(&i);
            if let Body::Shape(s) = &it.body {
                if self.show_outlines || selected || !self.show_stitches {
                    let col = if selected {
                        SEL_BLUE
                    } else if s.sew.line != LineKind::None {
                        c32(s.sew.line_color)
                    } else {
                        c32(s.sew.fill_color)
                    };
                    for sp in &s.paths {
                        let mut pts: Vec<Pos2> = sp.flatten().iter().map(|q| self.w2s(rect, *q)).collect();
                        if sp.closed && !pts.is_empty() {
                            pts.push(pts[0]);
                        }
                        if pts.len() >= 2 {
                            if selected && self.show_stitches {
                                dashed(painter, &pts, Stroke::new(1.0, col));
                            } else {
                                painter.add(egui::Shape::line(pts, Stroke::new(1.5, col)));
                            }
                        }
                    }
                }
            }
        }

        if self.tool == Tool::Select && !self.sel.is_empty() {
            let b = self.sel_bbox();
            if b.is_valid() {
                let hs = self.handles(rect, &b);
                let fr = Rect::from_two_pos(hs[0], hs[4]);
                painter.rect_stroke(fr, 0.0, Stroke::new(1.0, th.frame), StrokeKind::Middle);
                painter.line_segment([hs[1], hs[8]], Stroke::new(1.0, th.frame));
                for h in &hs[..8] {
                    painter.rect_filled(Rect::from_center_size(*h, egui::vec2(7.0, 7.0)), 0.0, th.handle);
                }
                painter.circle_filled(hs[8], 4.5, Color32::from_rgb(230, 30, 30));
            }
        }
        if self.copy_hint {
            // a "+" badge by the pointer: dropping makes a copy
            if let Some(c) = self.cursor_mm {
                let s = self.w2s(rect, c) + egui::vec2(14.0, 14.0);
                painter.circle_filled(s, 9.0, Color32::from_rgb(40, 160, 70));
                painter.text(s, Align2::CENTER_CENTER, "+", FontId::proportional(15.0), Color32::WHITE);
            }
        }

        if self.tool == Tool::Nodes {
            for &i in &self.sel {
                if let Some(Body::Shape(s)) = self.items.get(i).map(|x| &x.body) {
                    for (si, sp) in s.paths.iter().enumerate() {
                        for (ni, n) in sp.nodes.iter().enumerate() {
                            let np = self.w2s(rect, n.p);
                            let main = self.node_sel == Some((i, si, ni));
                            let active = main || self.nodes_sel.contains(&(i, si, ni));
                            if main {
                                for h in [n.cin, n.cout] {
                                    if h.dist(n.p) > 1e-9 {
                                        let hs = self.w2s(rect, h);
                                        painter.line_segment([np, hs], Stroke::new(1.0, SEL_BLUE));
                                        painter.circle_filled(hs, 3.5, SEL_BLUE);
                                    }
                                }
                            }
                            let r = Rect::from_center_size(np, egui::vec2(7.0, 7.0));
                            painter.rect_filled(r, 0.0, if active { SEL_BLUE } else { Color32::WHITE });
                            painter.rect_stroke(r, 0.0, Stroke::new(1.0, SEL_BLUE), StrokeKind::Middle);
                        }
                    }
                }
            }
        }

        // orientation lines of the selected objects
        let guide_col = Color32::from_rgb(255, 140, 0);
        let pick_col = Color32::from_rgb(0, 200, 255);
        let picked = self.guide_ok(self.guide_sel);
        let hovered = self.guide_ok(self.guide_hover);
        let moving = if let Drag::GuideEnd { item, k, .. } = &self.drag { Some((*item, *k)) } else { None };
        for &i in &self.sel {
            if let Some(Body::Shape(s)) = self.items.get(i).map(|x| &x.body) {
                if self.tool != Tool::Guide && s.sew.dir_mode != DirMode::Manual {
                    continue;
                }
                for (k, g) in s.guides.iter().enumerate() {
                    if moving == Some((i, k)) {
                        continue;
                    }
                    let hi = picked == Some((i, k)) || hovered == Some((i, k));
                    let (col, w) = if hi { (pick_col, 3.5) } else { (guide_col, 2.0) };
                    let (a, b) = (self.w2s(rect, g[0]), self.w2s(rect, g[1]));
                    painter.line_segment([a, b], Stroke::new(w + 1.5, Color32::from_black_alpha(90)));
                    painter.line_segment([a, b], Stroke::new(w, col));
                    let r = if picked == Some((i, k)) { 5.5 } else { 3.5 };
                    painter.circle_filled(a, r, col);
                    painter.circle_filled(b, r, col);
                    if self.tool == Tool::Guide || hi {
                        painter.text(a.lerp(b, 0.5) + egui::vec2(6.0, -6.0), Align2::LEFT_BOTTOM, format!("{} · {:.0}°", k + 1, crate::guided::guide_angle(g)), FontId::proportional(12.0), col);
                    }
                }
            }
        }

        let preview = match &self.drag {
            Drag::Guide { start, cur } => Some(([*start, *cur], None)),
            Drag::GuideEnd { item, k, line, .. } => Some((*line, Some((*item, *k)))),
            _ => None,
        };
        if let Some((line, skip)) = preview {
            let problem = self.guide_problem(line[0], line[1], skip);
            let col = if problem.is_none() { Color32::from_rgb(40, 170, 70) } else { Color32::from_rgb(220, 50, 50) };
            let (a, b) = (self.w2s(rect, line[0]), self.w2s(rect, line[1]));
            painter.line_segment([a, b], Stroke::new(2.0, col));
            painter.circle_filled(a, 3.5, col);
            painter.circle_filled(b, 3.5, col);
            let ang = crate::guided::guide_angle(&line);
            let label = match problem {
                None => format!("{ang:.0}°"),
                Some(why) => format!("{ang:.0}° — {why}"),
            };
            painter.text(b + egui::vec2(10.0, 10.0), Align2::LEFT_TOP, label, FontId::proportional(12.0), col);
        }

        if let Drag::Knife { start, cur } = &self.drag {
            let col = Color32::from_rgb(235, 70, 60);
            let (a, b) = (self.w2s(rect, *start), self.w2s(rect, *cur));
            let len = a.distance(b);
            if len > 0.5 {
                // dashed cutting line
                let dir = (b - a) / len;
                let mut t = 0.0;
                while t < len {
                    let e = (t + 7.0).min(len);
                    painter.line_segment([a + dir * t, a + dir * e], Stroke::new(2.0, col));
                    t += 11.0;
                }
            }
            painter.circle_filled(a, 3.5, col);
            painter.text(b + egui::vec2(10.0, 10.0), Align2::LEFT_TOP, "🔪", FontId::proportional(16.0), col);
        }

        // where the Organizar dialog would put its copies / lines
        let arr_col = Color32::from_rgb(230, 120, 20);
        for o in self.arrange_preview() {
            let pts: Vec<Pos2> = o.iter().map(|q| self.w2s(rect, *q)).collect();
            dashed(painter, &pts, Stroke::new(1.5, arr_col));
        }

        match &self.drag {
            Drag::Box { start, cur } | Drag::NodeBox { start, cur } => {
                let r = Rect::from_two_pos(self.w2s(rect, *start), self.w2s(rect, *cur));
                painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(30, 90, 220, 30));
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, SEL_BLUE), StrokeKind::Middle);
            }
            Drag::Lasso { pts, .. } => {
                let mut s: Vec<Pos2> = pts.iter().map(|q| self.w2s(rect, *q)).collect();
                if s.len() >= 3 {
                    s.push(s[0]);
                }
                dashed(painter, &s, Stroke::new(1.5, SEL_BLUE));
            }
            Drag::Pencil { pts } => {
                let s: Vec<Pos2> = pts.iter().map(|q| self.w2s(rect, *q)).collect();
                painter.add(egui::Shape::line(s, Stroke::new(2.0, SEL_BLUE)));
            }
            Drag::NewShape { start, cur } => {
                let (shape, _) = self.new_shape(*start, *cur);
                for sp in &shape.paths {
                    let mut pts: Vec<Pos2> = sp.flatten().iter().map(|q| self.w2s(rect, *q)).collect();
                    if sp.closed && !pts.is_empty() {
                        pts.push(pts[0]);
                    }
                    painter.add(egui::Shape::line(pts, Stroke::new(1.5, SEL_BLUE)));
                }
                painter.text(
                    self.w2s(rect, *cur) + egui::vec2(10.0, 10.0),
                    Align2::LEFT_TOP,
                    format!("{} × {}", self.units.num((cur.x - start.x).abs()), self.units.fmt((cur.y - start.y).abs())),
                    FontId::proportional(12.0),
                    th.ink,
                );
            }
            _ => {}
        }
        if self.tool == Tool::Pen && !self.pen.is_empty() {
            let mut nodes = self.pen.clone();
            if let (Some(c), Drag::None) = (self.cursor_mm, &self.drag) {
                nodes.push(Node::corner(self.snap_pt(c)));
            }
            let sp = SubPath { nodes, closed: false };
            let pts: Vec<Pos2> = sp.flatten().iter().map(|q| self.w2s(rect, *q)).collect();
            painter.add(egui::Shape::line(pts, Stroke::new(1.5, SEL_BLUE)));
            for n in &self.pen {
                painter.rect_filled(Rect::from_center_size(self.w2s(rect, n.p), egui::vec2(6.0, 6.0)), 0.0, SEL_BLUE);
            }
        }

        self.draw_guides(painter, rect);
        self.draw_measure(painter, rect);
        self.draw_rulers(painter, rect);
    }

    /// The guide lines across the whole canvas, and the one being dragged.
    fn draw_guides(&self, painter: &egui::Painter, rect: Rect) {
        let col = Color32::from_rgb(0, 170, 220);
        let moving = if let Drag::RulerGuide { vertical, idx, pos, remove } = &self.drag { Some((*vertical, *idx, *pos, *remove)) } else { None };
        if self.show_guides {
            for (vertical, list) in [(true, &self.guides.x), (false, &self.guides.y)] {
                for (i, &v) in list.iter().enumerate() {
                    if moving.is_some_and(|m| m.0 == vertical && m.1 == Some(i)) {
                        continue;
                    }
                    self.guide_line(painter, rect, vertical, v, Stroke::new(1.0, col));
                }
            }
        }
        if let Some((vertical, _, pos, remove)) = moving {
            let c = if remove { Color32::from_rgb(220, 60, 60) } else { col };
            self.guide_line(painter, rect, vertical, pos, Stroke::new(1.5, c));
            let at = self.w2s(rect, p(pos, pos));
            let (anchor, tp) = if vertical { (Align2::LEFT_TOP, Pos2::new(at.x + 5.0, rect.min.y + RULER_PX + 4.0)) } else { (Align2::LEFT_BOTTOM, Pos2::new(rect.min.x + RULER_PX + 4.0, at.y - 3.0)) };
            let label = if remove { "solte para apagar".to_string() } else { self.units.fmt(pos) };
            painter.text(tp, anchor, label, FontId::proportional(11.0), c);
        }
    }

    fn guide_line(&self, painter: &egui::Painter, rect: Rect, vertical: bool, v: f64, st: Stroke) {
        if vertical {
            let x = self.w2s(rect, p(v, 0.0)).x;
            painter.line_segment([Pos2::new(x, rect.min.y), Pos2::new(x, rect.max.y)], st);
        } else {
            let y = self.w2s(rect, p(0.0, v)).y;
            painter.line_segment([Pos2::new(rect.min.x, y), Pos2::new(rect.max.x, y)], st);
        }
    }

    /// The measuring line with its length and angle.
    fn draw_measure(&self, painter: &egui::Painter, rect: Rect) {
        let line = match &self.drag {
            Drag::Measure { start, cur } => Some((*start, *cur)),
            _ if self.tool == Tool::Measure => self.measure,
            _ => None,
        };
        let Some((a, b)) = line else { return };
        let col = Color32::from_rgb(215, 40, 150);
        let (sa, sb) = (self.w2s(rect, a), self.w2s(rect, b));
        painter.line_segment([sa, sb], Stroke::new(3.0, Color32::from_black_alpha(70)));
        painter.line_segment([sa, sb], Stroke::new(1.5, col));
        // short bars across both ends
        let dir = sb - sa;
        if dir.length() > 1.0 {
            let n = egui::vec2(-dir.y, dir.x).normalized() * 6.0;
            for e in [sa, sb] {
                painter.line_segment([e - n, e + n], Stroke::new(1.5, col));
            }
        }
        let (d, ang) = measure::measure(a, b);
        let u = self.units;
        let text = format!("{}  ·  {:.1}°\nΔx {}  Δy {}", u.fmt(d), ang, u.num(b.x - a.x), u.fmt(b.y - a.y));
        let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), Color32::WHITE);
        let at = sb + egui::vec2(12.0, 10.0);
        let r = Rect::from_min_size(at, galley.size()).expand(4.0);
        painter.rect_filled(r, 4.0, col);
        painter.galley(at, galley, Color32::WHITE);
    }

    fn draw_template(&self, painter: &egui::Painter, rect: Rect) {
        let Some(t) = &self.template else { return };
        if !t.visible {
            return;
        }
        let h = t.width_mm * t.aspect;
        let r = Rect::from_two_pos(
            self.w2s(rect, p(t.center.x - t.width_mm / 2.0, t.center.y - h / 2.0)),
            self.w2s(rect, p(t.center.x + t.width_mm / 2.0, t.center.y + h / 2.0)),
        );
        let a = (t.opacity * 255.0) as u8;
        painter.image(t.tex.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::from_white_alpha(a));
    }

    fn draw_stitches(&self, painter: &egui::Painter, rect: Rect) {
        let limit = if self.sim_pos >= self.stream.len() as f64 { usize::MAX } else { self.sim_pos as usize };
        let tw_max = (22.5 * self.look.thread_mm as f32).max(1.2);
        let tw = (self.look.thread_mm as f32 * self.zoom).clamp(1.2, tw_max);
        let lv = self.look.light();
        let light = egui::vec2(lv.x as f32, lv.y as f32);
        let shine = self.look.shine as f32;
        let realistic = self.realistic;
        let flush = |line: &mut Vec<Pos2>, color: u8| {
            if line.len() >= 2 {
                let pts = std::mem::take(line);
                let c = c32(color);
                if realistic {
                    let mut mesh = egui::Mesh::default();
                    for w in pts.windows(2) {
                        thread_quad(&mut mesh, w[0], w[1], c, tw, light, shine);
                    }
                    painter.add(egui::Shape::mesh(mesh));
                } else {
                    painter.add(egui::Shape::line(pts, Stroke::new(1.0, c)));
                }
            } else {
                line.clear();
            }
        };
        let mut color = self.runs.first().map(|r| r.color).unwrap_or(20);
        let mut pos = p(0.0, 0.0);
        let mut line: Vec<Pos2> = Vec::new();
        let mut last_drawn = None;
        for (k, c) in self.stream.iter().enumerate() {
            if k >= limit {
                break;
            }
            match c {
                Cmd::Stitch(q) => {
                    if line.is_empty() {
                        line.push(self.w2s(rect, pos));
                    }
                    line.push(self.w2s(rect, *q));
                    pos = *q;
                    last_drawn = Some(*q);
                    if line.len() > 4000 {
                        let last = *line.last().unwrap();
                        flush(&mut line, color);
                        line.push(last);
                    }
                }
                Cmd::Jump(q, _) => {
                    flush(&mut line, color);
                    if self.show_jumps && k > 0 {
                        painter.line_segment([self.w2s(rect, pos), self.w2s(rect, *q)], Stroke::new(0.7, Color32::from_rgba_unmultiplied(220, 0, 0, 140)));
                    }
                    pos = *q;
                }
                Cmd::ColorChange(c) => {
                    flush(&mut line, color);
                    color = *c;
                }
                Cmd::End => {}
            }
        }
        flush(&mut line, color);
        if self.show_cuts {
            let halo = Stroke::new(3.6, Color32::WHITE);
            let ink = Stroke::new(1.4, Color32::from_rgb(30, 30, 40));
            let mut drawn: Vec<Pos2> = Vec::new();
            for &(idx, pt) in &self.cuts {
                if idx >= limit {
                    continue;
                }
                let sp = self.w2s(rect, pt);
                if drawn.iter().any(|d| d.distance(sp) < 12.0) {
                    continue;
                }
                drawn.push(sp);
                let sc = render::scissors(p(sp.x as f64, sp.y as f64), 16.0);
                let to_pos = |q: P| Pos2::new(q.x as f32, q.y as f32);
                for st in [halo, ink] {
                    for [a, b] in sc.lines {
                        painter.line_segment([to_pos(a), to_pos(b)], st);
                    }
                    for (c, r) in sc.rings {
                        painter.circle_stroke(to_pos(c), r as f32, st);
                    }
                }
            }
        }
        if limit != usize::MAX {
            if let Some(q) = last_drawn {
                painter.circle_stroke(self.w2s(rect, q), 6.0, Stroke::new(2.0, Color32::from_rgb(230, 30, 30)));
            }
        }
    }

    fn draw_rulers(&self, painter: &egui::Painter, rect: Rect) {
        let t = RULER_PX;
        let th = self.theme();
        let bg = th.ruler_bg;
        painter.rect_filled(Rect::from_min_max(rect.min, Pos2::new(rect.max.x, rect.min.y + t)), 0.0, bg);
        painter.rect_filled(Rect::from_min_max(rect.min, Pos2::new(rect.min.x + t, rect.max.y)), 0.0, bg);
        let ink = th.ruler_ink;
        let z = self.zoom as f64;
        let u = self.units;
        let (step, label_every) = u.ruler_steps(z);
        let is_major = |v: f64| ((v / label_every) - (v / label_every).round()).abs() < 1e-6;
        let w0 = self.s2w(rect, rect.min);
        let w1 = self.s2w(rect, rect.max);
        let mut x = (w0.x / step).floor() * step;
        while x <= w1.x {
            let sx = self.w2s(rect, p(x, 0.0)).x;
            if sx > rect.min.x + t {
                let major = is_major(x);
                let len = if major { 10.0 } else { 4.0 };
                painter.line_segment([Pos2::new(sx, rect.min.y + t - len), Pos2::new(sx, rect.min.y + t)], Stroke::new(1.0, ink));
                if major {
                    painter.text(Pos2::new(sx + 2.0, rect.min.y + 1.0), Align2::LEFT_TOP, u.ruler_label(x), FontId::proportional(9.5), ink);
                }
            }
            x += step;
        }
        let mut y = (w0.y / step).floor() * step;
        while y <= w1.y {
            let sy = self.w2s(rect, p(0.0, y)).y;
            if sy > rect.min.y + t {
                let major = is_major(y);
                let len = if major { 10.0 } else { 4.0 };
                painter.line_segment([Pos2::new(rect.min.x + t - len, sy), Pos2::new(rect.min.x + t, sy)], Stroke::new(1.0, ink));
                if major {
                    painter.text(Pos2::new(rect.min.x + 1.0, sy + 1.0), Align2::LEFT_TOP, u.ruler_label(y), FontId::proportional(9.5), ink);
                }
            }
            y += step;
        }
        painter.rect_filled(Rect::from_min_size(rect.min, egui::vec2(t, t)), 0.0, th.ruler_corner);
        painter.text(rect.min + egui::vec2(2.0, 3.0), Align2::LEFT_TOP, u.key(), FontId::proportional(9.0), ink);
        // where the guide lines are, marked on the rulers
        if self.show_guides {
            let gc = Color32::from_rgb(0, 170, 220);
            for &x in &self.guides.x {
                let sx = self.w2s(rect, p(x, 0.0)).x;
                if sx > rect.min.x + t {
                    painter.add(egui::Shape::convex_polygon(vec![Pos2::new(sx - 4.0, rect.min.y + t - 6.0), Pos2::new(sx + 4.0, rect.min.y + t - 6.0), Pos2::new(sx, rect.min.y + t)], gc, Stroke::NONE));
                }
            }
            for &y in &self.guides.y {
                let sy = self.w2s(rect, p(0.0, y)).y;
                if sy > rect.min.y + t {
                    painter.add(egui::Shape::convex_polygon(vec![Pos2::new(rect.min.x + t - 6.0, sy - 4.0), Pos2::new(rect.min.x + t - 6.0, sy + 4.0), Pos2::new(rect.min.x + t, sy)], gc, Stroke::NONE));
                }
            }
        }
        if let Some(c) = self.cursor_mm {
            let s = self.w2s(rect, c);
            painter.line_segment([Pos2::new(s.x, rect.min.y), Pos2::new(s.x, rect.min.y + t)], Stroke::new(1.0, Color32::RED));
            painter.line_segment([Pos2::new(rect.min.x, s.y), Pos2::new(rect.min.x + t, s.y)], Stroke::new(1.0, Color32::RED));
        }
    }
}

fn shade(c: Color32, k: f32) -> Color32 {
    let f = |v: u8| (v as f32 * k).clamp(0.0, 255.0) as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// One stitch drawn as a lit, rounded thread: a soft shadow on the fabric
/// opposite the light, dark edges, a sheen along its middle that is brightest
/// where the thread lies across the light, and slightly darker ends where it
/// dives into the needle hole.
fn thread_quad(mesh: &mut egui::Mesh, a: Pos2, b: Pos2, c: Color32, tw: f32, light: Vec2, shine: f32) {
    let d = b - a;
    let len = d.length();
    if len < 0.05 {
        return;
    }
    let dir = d / len;
    let nrm = egui::vec2(-dir.y, dir.x);
    // a thread lying across the light shines the most
    let across = 1.0 - (dir.x * light.x + dir.y * light.y).abs();
    let body = shade(c, 0.80 + 0.22 * across);
    let edge = shade(c, 0.42);
    let hi = mix(body, Color32::WHITE, ((0.12 + 0.30 * across) * shine).clamp(0.0, 0.95));
    let tip = shade(c, 0.62);
    // ends pulled in a little, so stitches read as separate threads
    let inset = (tw * 0.22).min(len * 0.2);
    let a = a + dir * inset;
    let b = b - dir * inset;
    let h = nrm * (tw * 0.5);

    // shadow opposite the light
    let o = -light * (0.65 * tw * 0.45);
    let sh = Color32::from_black_alpha(60);
    let base = mesh.vertices.len() as u32;
    let ext = dir * (tw * 0.15);
    for q in [a - ext + o - h * 1.1, a - ext + o + h * 1.1, b + ext + o + h * 1.1, b + ext + o - h * 1.1] {
        mesh.colored_vertex(q, sh);
    }
    mesh.add_triangle(base, base + 1, base + 2);
    mesh.add_triangle(base, base + 2, base + 3);

    // thread: three lanes across (edge, sheen, edge) at the ends and middle
    let m = a.lerp(b, 0.5);
    let sheen = h * (0.3 * nrm.dot(light));
    let base = mesh.vertices.len() as u32;
    for (q, mid) in [(a, false), (m, true), (b, false)] {
        mesh.colored_vertex(q - h, edge);
        // the sheen sits towards the light regardless of stitch direction
        mesh.colored_vertex(q + sheen, if mid { hi } else { tip });
        mesh.colored_vertex(q + h, edge);
    }
    for s in 0..2u32 {
        let r0 = base + s * 3;
        let r1 = r0 + 3;
        for l in 0..2u32 {
            mesh.add_triangle(r0 + l, r0 + l + 1, r1 + l + 1);
            mesh.add_triangle(r0 + l, r1 + l + 1, r1 + l);
        }
    }
}

fn same_sew(a: &Sewing, b: &Sewing) -> bool {
    a.line == b.line
        && a.line_color == b.line_color
        && a.fill == b.fill
        && a.fill_color == b.fill_color
        && a.run_pitch == b.run_pitch
        && a.satin_width == b.satin_width
        && a.satin_density == b.satin_density
        && a.fill_density == b.fill_density
        && a.fill_angle == b.fill_angle
        && a.fill_stitch_len == b.fill_stitch_len
        && a.underlay == b.underlay
        && a.pull_comp == b.pull_comp
        && a.dir_mode == b.dir_mode
        && a.skip_under == b.skip_under
}

fn dashed(painter: &egui::Painter, pts: &[Pos2], stroke: Stroke) {
    let dash = 5.0;
    let mut on = true;
    let mut acc = 0.0;
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let l = a.distance(b);
        if l < 1e-3 {
            continue;
        }
        let mut t0 = 0.0;
        while t0 < l {
            let t1 = (t0 + dash - acc).min(l);
            if on {
                painter.line_segment([a + (b - a) * (t0 / l), a + (b - a) * (t1 / l)], stroke);
            }
            acc += t1 - t0;
            if acc >= dash - 1e-3 {
                acc = 0.0;
                on = !on;
            }
            t0 = t1;
        }
    }
}

fn draw_colors_preview(painter: &egui::Painter, rect: Rect, runs: &[Run], colors: &[u8], th: Theme) {
    painter.rect_filled(rect, 3.0, th.fabric);
    painter.rect_stroke(rect, 3.0, Stroke::new(1.0, th.border), StrokeKind::Inside);
    let mut b = BBox::empty();
    let mut total_pts = 0usize;
    for r in runs {
        for seg in &r.segs {
            total_pts += seg.len();
            for q in seg {
                b.add(*q);
            }
        }
    }
    if !b.is_valid() {
        return;
    }
    let s = ((rect.width() - 20.0) as f64 / b.w().max(0.1)).min((rect.height() - 20.0) as f64 / b.h().max(0.1));
    let c = b.center();
    let map = |q: P| rect.center() + egui::vec2(((q.x - c.x) * s) as f32, ((q.y - c.y) * s) as f32);
    let stride = if total_pts > 20_000 { (total_pts + 19_999) / 20_000 } else { 1 };
    for (k, r) in runs.iter().enumerate() {
        let col = c32(colors.get(k).copied().unwrap_or(r.color));
        for seg in &r.segs {
            if seg.len() < 2 {
                continue;
            }
            let pts: Vec<Pos2> = if stride == 1 {
                seg.iter().map(|q| map(*q)).collect()
            } else {
                let last = seg.len() - 1;
                seg.iter()
                    .enumerate()
                    .filter(|&(i, _)| i == 0 || i == last || i % stride == 0)
                    .map(|(_, q)| map(*q))
                    .collect()
            };
            if pts.len() >= 2 {
                painter.add(egui::Shape::line(pts, Stroke::new(1.2, col)));
            }
        }
    }
}

fn draw_thumb(painter: &egui::Painter, rect: Rect, it: &Item) {
    painter.rect_filled(rect, 2.0, Color32::WHITE);
    painter.rect_stroke(rect, 2.0, Stroke::new(1.0, Color32::from_rgb(60, 90, 200)), StrokeKind::Inside);
    let b = it.bbox();
    if !b.is_valid() {
        return;
    }
    let s = ((rect.width() - 8.0) as f64 / b.w().max(0.1)).min((rect.height() - 8.0) as f64 / b.h().max(0.1));
    let c = b.center();
    let map = |q: &P| rect.center() + egui::vec2(((q.x - c.x) * s) as f32, ((q.y - c.y) * s) as f32);
    match &it.body {
        Body::Stitches(runs) => {
            for r in runs {
                for seg in &r.segs {
                    let pts: Vec<Pos2> = seg.iter().map(map).collect();
                    if pts.len() >= 2 {
                        painter.add(egui::Shape::line(pts, Stroke::new(1.0, c32(r.color))));
                    }
                }
            }
        }
        Body::Shape(sh) => {
            let filled = sh.sew.fill != FillKind::None && sh.is_closed();
            let col = if filled { sh.sew.fill_color } else { sh.sew.line_color };
            if filled {
                // quick fill preview with horizontal scanlines
                let polys: Vec<Vec<P>> = sh.paths.iter().filter(|p| p.closed).map(|p| p.flatten()).collect();
                let rows = 18;
                for k in 0..rows {
                    let y = b.min.y + b.h() * (k as f64 + 0.5) / rows as f64;
                    let mut xs: Vec<f64> = Vec::new();
                    for poly in &polys {
                        for i in 0..poly.len() {
                            let (a, bb) = (poly[i], poly[(i + 1) % poly.len()]);
                            if (a.y <= y) != (bb.y <= y) {
                                xs.push(a.x + (y - a.y) / (bb.y - a.y) * (bb.x - a.x));
                            }
                        }
                    }
                    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
                    for pair in xs.chunks(2) {
                        if pair.len() == 2 {
                            painter.line_segment([map(&p(pair[0], y)), map(&p(pair[1], y))], Stroke::new(2.0, c32(col)));
                        }
                    }
                }
            }
            for sp in &sh.paths {
                let mut pts: Vec<Pos2> = sp.flatten().iter().map(map).collect();
                if sp.closed && !pts.is_empty() {
                    pts.push(pts[0]);
                }
                if pts.len() >= 2 {
                    let lc = if sh.sew.line != LineKind::None { sh.sew.line_color } else { col };
                    painter.add(egui::Shape::line(pts, Stroke::new(1.2, c32(lc))));
                }
            }
        }
    }
}
