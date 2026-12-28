//! A small built-in file chooser (no system dialog libraries needed).

use eframe::egui;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Purpose {
    Import,
    OpenProject,
    SaveProject,
    ExportPes,
    ExportPec,
    ExportDst,
    ExportExp,
    ExportJef,
    TemplateImage,
}

impl Purpose {
    pub fn title(self) -> &'static str {
        match self {
            Purpose::Import => "Importar (bordado, SVG, imagem ou projeto)",
            Purpose::OpenProject => "Abrir projeto",
            Purpose::SaveProject => "Salvar projeto",
            Purpose::ExportPes => "Exportar bordado PES",
            Purpose::ExportPec => "Exportar bordado PEC",
            Purpose::ExportDst => "Exportar bordado DST",
            Purpose::ExportExp => "Exportar bordado EXP",
            Purpose::ExportJef => "Exportar bordado JEF",
            Purpose::TemplateImage => "Abrir imagem de fundo (modelo)",
        }
    }
    pub fn exts(self) -> &'static [&'static str] {
        match self {
            Purpose::Import => &["pes", "pec", "dst", "exp", "jef", "svg", "png", "jpg", "jpeg", "bordado"],
            Purpose::OpenProject | Purpose::SaveProject => &["bordado"],
            Purpose::ExportPes => &["pes"],
            Purpose::ExportPec => &["pec"],
            Purpose::ExportDst => &["dst"],
            Purpose::ExportExp => &["exp"],
            Purpose::ExportJef => &["jef"],
            Purpose::TemplateImage => &["png", "jpg", "jpeg"],
        }
    }
    pub fn saving(self) -> bool {
        matches!(
            self,
            Purpose::SaveProject | Purpose::ExportPes | Purpose::ExportPec | Purpose::ExportDst | Purpose::ExportExp | Purpose::ExportJef
        )
    }
}

pub struct FileDialog {
    pub open: bool,
    pub purpose: Purpose,
    pub dir: PathBuf,
    pub name: String,
    entries: Vec<(String, bool)>,
    dir_text: String,
    selected: Option<String>,
    pub error: Option<String>,
}

impl FileDialog {
    pub fn new() -> Self {
        let dir = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
        FileDialog {
            open: false,
            purpose: Purpose::Import,
            dir_text: dir.display().to_string(),
            dir,
            name: String::new(),
            entries: Vec::new(),
            selected: None,
            error: None,
        }
    }

    pub fn show_for(&mut self, purpose: Purpose, default_name: &str) {
        self.purpose = purpose;
        self.open = true;
        self.selected = None;
        self.error = None;
        if purpose.saving() {
            let ext = purpose.exts()[0];
            self.name = format!("{}.{}", default_name, ext);
        } else {
            self.name.clear();
        }
        self.refresh();
    }

    fn refresh(&mut self) {
        self.dir_text = self.dir.display().to_string();
        self.entries.clear();
        let exts = self.purpose.exts();
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                let is_dir = e.path().is_dir();
                let ok = is_dir
                    || Path::new(&name).extension().map_or(false, |x| exts.contains(&x.to_string_lossy().to_lowercase().as_str()));
                if ok {
                    self.entries.push((name, is_dir));
                }
            }
        }
        self.entries.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    }

    /// Returns the chosen path when the person confirms.
    pub fn ui(&mut self, ctx: &egui::Context) -> Option<PathBuf> {
        if !self.open {
            return None;
        }
        let mut result = None;
        let mut open = self.open;
        let mut go: Option<PathBuf> = None;
        egui::Window::new(self.purpose.title())
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([560.0, 420.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("⬆ Acima").clicked() {
                        if let Some(par) = self.dir.parent() {
                            go = Some(par.to_path_buf());
                        }
                    }
                    if ui.button("🏠 Início").clicked() {
                        if let Some(h) = std::env::var_os("HOME") {
                            go = Some(PathBuf::from(h));
                        }
                    }
                    let r = ui.add(egui::TextEdit::singleline(&mut self.dir_text).desired_width(f32::INFINITY));
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        go = Some(PathBuf::from(self.dir_text.clone()));
                    }
                });
                ui.label(format!("Tipos: {}", self.purpose.exts().iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join("  ")));
                ui.separator();
                let h = (ui.available_height() - 70.0).max(120.0);
                egui::ScrollArea::vertical().max_height(h).auto_shrink([false, false]).show(ui, |ui| {
                    for (name, is_dir) in self.entries.clone() {
                        let label = if is_dir { format!("📁 {name}") } else { format!("📄 {name}") };
                        let sel = self.selected.as_deref() == Some(name.as_str());
                        let r = ui.selectable_label(sel, label);
                        if r.clicked() {
                            if is_dir {
                                go = Some(self.dir.join(&name));
                            } else {
                                self.selected = Some(name.clone());
                                self.name = name.clone();
                            }
                        }
                        if r.double_clicked() && !is_dir {
                            result = Some(self.dir.join(&name));
                        }
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("Nome:");
                    ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(300.0));
                    let label = if self.purpose.saving() { "Salvar" } else { "Abrir" };
                    if ui.button(label).clicked() && !self.name.trim().is_empty() {
                        let mut name = self.name.trim().to_string();
                        if self.purpose.saving() {
                            let ext = self.purpose.exts()[0];
                            if !name.to_lowercase().ends_with(&format!(".{ext}")) {
                                name = format!("{name}.{ext}");
                            }
                        }
                        let p = if Path::new(&name).is_absolute() { PathBuf::from(name) } else { self.dir.join(name) };
                        result = Some(p);
                    }
                });
                if let Some(e) = &self.error {
                    ui.colored_label(egui::Color32::RED, e);
                }
            });
        if let Some(d) = go {
            if d.is_dir() {
                self.dir = d;
                self.selected = None;
                self.refresh();
            }
        }
        self.open = open;
        if result.is_some() {
            self.open = false;
        }
        result
    }
}
