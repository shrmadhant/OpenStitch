//! A small built-in file chooser (no system dialog libraries needed).

use crate::formats::Format;
use eframe::egui;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Purpose {
    Import,
    OpenProject,
    SaveProject,
    ExportPes,
    Export(Format),
    TemplateImage,
    PickFolder,
    ImportChart,
    ExportChart,
}

impl Purpose {
    pub fn title(self) -> String {
        match self {
            Purpose::Import => "Importar (bordado, vetor, imagem ou projeto)".into(),
            Purpose::OpenProject => "Abrir projeto".into(),
            Purpose::SaveProject => "Salvar projeto".into(),
            Purpose::ExportPes => format!("Exportar bordado {}", Format::Pes.label()),
            Purpose::Export(f) => format!("Exportar bordado {}", f.label()),
            Purpose::TemplateImage => "Abrir imagem de fundo (modelo)".into(),
            Purpose::PickFolder => "Escolher pasta".into(),
            Purpose::ImportChart => "Importar cartela de linhas (CSV)".into(),
            Purpose::ExportChart => "Exportar cartela de linhas (CSV)".into(),
        }
    }
    pub fn exts(self) -> Vec<&'static str> {
        match self {
            Purpose::Import => {
                let mut v: Vec<&'static str> = Format::ALL.iter().map(|f| f.ext()).collect();
                v.extend(["svg", "wmf", "emf", "png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp", "bordado"]);
                v
            }
            Purpose::OpenProject | Purpose::SaveProject => vec!["bordado"],
            Purpose::ExportPes => vec![Format::Pes.ext()],
            Purpose::Export(f) => vec![f.ext()],
            Purpose::TemplateImage => vec!["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp"],
            Purpose::PickFolder => Vec::new(),
            Purpose::ImportChart | Purpose::ExportChart => vec!["csv"],
        }
    }
    pub fn saving(self) -> bool {
        matches!(self, Purpose::SaveProject | Purpose::ExportPes | Purpose::Export(_) | Purpose::ExportChart)
    }
    pub fn picking_folder(self) -> bool {
        self == Purpose::PickFolder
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
        if purpose.picking_folder() {
            if !default_name.is_empty() {
                let p = PathBuf::from(default_name);
                if p.is_dir() {
                    self.dir = p;
                }
            }
            self.name.clear();
        } else if purpose.saving() {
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
        let folders_only = self.purpose.picking_folder();
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                let is_dir = e.path().is_dir();
                let ok = is_dir
                    || (!folders_only
                        && Path::new(&name).extension().map_or(false, |x| exts.contains(&x.to_string_lossy().to_lowercase().as_str())));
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
                if self.purpose.picking_folder() {
                    ui.label("Mostrando apenas pastas. Entre na pasta desejada e clique em OK.");
                } else {
                    let tipos = self.purpose.exts().iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join("  ");
                    ui.add(egui::Label::new(format!("Tipos: {tipos}")).wrap());
                }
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
                if self.purpose.picking_folder() {
                    ui.horizontal(|ui| {
                        if ui.button("OK").on_hover_text("Usar a pasta aberta agora").clicked() {
                            let typed = PathBuf::from(self.dir_text.trim());
                            let chosen = if typed.is_dir() { typed } else { self.dir.clone() };
                            result = Some(chosen);
                        }
                        ui.add(egui::Label::new(self.dir.display().to_string()).wrap());
                    });
                } else {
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
                }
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
