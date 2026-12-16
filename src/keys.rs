//! Keyboard shortcuts and quick access toolbar actions.

use eframe::egui;
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    New,
    Open,
    Save,
    ExportPes,
    Undo,
    Redo,
    Copy,
    Cut,
    Paste,
    Duplicate,
    Group,
    Ungroup,
    SelectAll,
    Delete,
    SelectTool,
    NodesTool,
    PenLine,
    PenCurve,
    Pencil,
    Knife,
    Measure,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    ZoomReal,
    SewEarlier,
    SewLater,
    GroupColors,
    ToggleStitches,
    ToggleRealistic,
    ToggleGrid,
    ToggleJumps,
    ToggleCuts,
    Play,
    Center,
    MirrorH,
    MirrorV,
    Assistant,
    Settings,
}

pub const ALL: [Action; 39] = Action::ALL;

impl Action {
    pub const ALL: [Action; 39] = [
        Action::New,
        Action::Open,
        Action::Save,
        Action::ExportPes,
        Action::Undo,
        Action::Redo,
        Action::Copy,
        Action::Cut,
        Action::Paste,
        Action::Duplicate,
        Action::Group,
        Action::Ungroup,
        Action::SelectAll,
        Action::Delete,
        Action::SelectTool,
        Action::NodesTool,
        Action::PenLine,
        Action::PenCurve,
        Action::Pencil,
        Action::Knife,
        Action::Measure,
        Action::ZoomIn,
        Action::ZoomOut,
        Action::ZoomFit,
        Action::ZoomReal,
        Action::SewEarlier,
        Action::SewLater,
        Action::GroupColors,
        Action::ToggleStitches,
        Action::ToggleRealistic,
        Action::ToggleGrid,
        Action::ToggleJumps,
        Action::ToggleCuts,
        Action::Play,
        Action::Center,
        Action::MirrorH,
        Action::MirrorV,
        Action::Assistant,
        Action::Settings,
    ];

    fn index(self) -> usize {
        self as usize
    }

    pub fn key(self) -> &'static str {
        match self {
            Action::New => "novo",
            Action::Open => "abrir",
            Action::Save => "salvar",
            Action::ExportPes => "exportar_pes",
            Action::Undo => "desfazer",
            Action::Redo => "refazer",
            Action::Copy => "copiar",
            Action::Cut => "recortar",
            Action::Paste => "colar",
            Action::Duplicate => "duplicar",
            Action::Group => "agrupar",
            Action::Ungroup => "desagrupar",
            Action::SelectAll => "selecionar_tudo",
            Action::Delete => "excluir",
            Action::SelectTool => "selecionar",
            Action::NodesTool => "editar_pontos",
            Action::PenLine => "caneta_linha",
            Action::PenCurve => "caneta_curva",
            Action::Pencil => "lapis",
            Action::Knife => "faca",
            Action::Measure => "medir",
            Action::ZoomIn => "aproximar",
            Action::ZoomOut => "afastar",
            Action::ZoomFit => "ajustar_tela",
            Action::ZoomReal => "tamanho_real",
            Action::SewEarlier => "costurar_antes",
            Action::SewLater => "costurar_depois",
            Action::GroupColors => "otimizar_ordem",
            Action::ToggleStitches => "mostrar_pontos",
            Action::ToggleRealistic => "visual_realista",
            Action::ToggleGrid => "mostrar_grade",
            Action::ToggleJumps => "mostrar_saltos",
            Action::ToggleCuts => "mostrar_cortes",
            Action::Play => "reproduzir",
            Action::Center => "centralizar",
            Action::MirrorH => "espelhar_h",
            Action::MirrorV => "espelhar_v",
            Action::Assistant => "assistente",
            Action::Settings => "configuracoes",
        }
    }

    pub fn from_key(s: &str) -> Option<Action> {
        let s = s.trim();
        Action::ALL.iter().copied().find(|a| a.key() == s)
    }

    pub fn label(self) -> &'static str {
        match self {
            Action::New => "Novo desenho",
            Action::Open => "Abrir / importar",
            Action::Save => "Salvar projeto",
            Action::ExportPes => "Exportar PES",
            Action::Undo => "Desfazer",
            Action::Redo => "Refazer",
            Action::Copy => "Copiar",
            Action::Cut => "Recortar",
            Action::Paste => "Colar",
            Action::Duplicate => "Duplicar",
            Action::Group => "Agrupar",
            Action::Ungroup => "Desagrupar",
            Action::SelectAll => "Selecionar tudo",
            Action::Delete => "Excluir",
            Action::SelectTool => "Selecionar",
            Action::NodesTool => "Editar pontos",
            Action::PenLine => "Linha (caneta)",
            Action::PenCurve => "Curva (caneta)",
            Action::Pencil => "Lápis",
            Action::Knife => "Faca",
            Action::Measure => "Medir",
            Action::ZoomIn => "Aproximar",
            Action::ZoomOut => "Afastar",
            Action::ZoomFit => "Ajustar à tela",
            Action::ZoomReal => "Tamanho real (1:1)",
            Action::SewEarlier => "Costurar antes",
            Action::SewLater => "Costurar depois",
            Action::GroupColors => "Otimizar ordem",
            Action::ToggleStitches => "Mostrar pontos",
            Action::ToggleRealistic => "Visual realista",
            Action::ToggleGrid => "Mostrar grade",
            Action::ToggleJumps => "Mostrar saltos",
            Action::ToggleCuts => "Mostrar cortes",
            Action::Play => "Simular costura",
            Action::Center => "Centralizar",
            Action::MirrorH => "Espelhar horizontal",
            Action::MirrorV => "Espelhar vertical",
            Action::Assistant => "Assistente de IA",
            Action::Settings => "Configurações",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Action::New => "🗋",
            Action::Open => "📂",
            Action::Save => "💾",
            Action::ExportPes => "⮊",
            Action::Undo => "⟲",
            Action::Redo => "⟳",
            Action::Copy => "🗐",
            Action::Cut => "✂",
            Action::Paste => "📋",
            Action::Duplicate => "📑",
            Action::Group => "▣",
            Action::Ungroup => "⬚",
            Action::SelectAll => "☑",
            Action::Delete => "🗑",
            Action::SelectTool => "⬉",
            Action::NodesTool => "◆",
            Action::PenLine => "✒",
            Action::PenCurve => "〰",
            Action::Pencil => "✏",
            Action::Knife => "🔪",
            Action::Measure => "📏",
            Action::ZoomIn => "➕",
            Action::ZoomOut => "➖",
            Action::ZoomFit => "⛶",
            Action::ZoomReal => "📐",
            Action::SewEarlier => "⬆",
            Action::SewLater => "⬇",
            Action::GroupColors => "🎨",
            Action::ToggleStitches => "☷",
            Action::ToggleRealistic => "✨",
            Action::ToggleGrid => "▦",
            Action::ToggleJumps => "⤵",
            Action::ToggleCuts => "✄",
            Action::Play => "▶",
            Action::Center => "🎯",
            Action::MirrorH => "↔",
            Action::MirrorV => "↕",
            Action::Assistant => "💬",
            Action::Settings => "⚙",
        }
    }

    pub fn default_combo(self) -> Option<Combo> {
        use egui::Key;
        let ctrl = |key| Some(Combo { command: true, shift: false, alt: false, key });
        match self {
            Action::Open => ctrl(Key::O),
            Action::Save => ctrl(Key::S),
            Action::ExportPes => ctrl(Key::E),
            Action::Undo => ctrl(Key::Z),
            Action::Redo => ctrl(Key::Y),
            Action::Copy => ctrl(Key::C),
            Action::Cut => ctrl(Key::X),
            Action::Paste => ctrl(Key::V),
            Action::Duplicate => ctrl(Key::D),
            Action::Group => ctrl(Key::G),
            Action::Ungroup => Some(Combo { command: true, shift: true, alt: false, key: Key::G }),
            Action::SelectAll => ctrl(Key::A),
            Action::Delete => Some(Combo { command: false, shift: false, alt: false, key: Key::Delete }),
            _ => None,
        }
    }

    /// Clipboard shortcuts are turned into OS clipboard events and cannot change.
    pub fn fixed(self) -> bool {
        matches!(self, Action::Copy | Action::Cut | Action::Paste)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo {
    pub command: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: egui::Key,
}

impl Combo {
    pub fn text(&self) -> String {
        let mut parts: Vec<&str> = Vec::with_capacity(4);
        if self.command {
            parts.push("Ctrl");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.alt {
            parts.push("Alt");
        }
        parts.push(self.key.name());
        parts.join("+")
    }

    pub fn parse(s: &str) -> Option<Combo> {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        let mut command = false;
        let mut shift = false;
        let mut alt = false;
        let mut key: Option<egui::Key> = None;

        // handle a trailing "+" key such as "+" or "Ctrl++"
        let (rest, trailing_plus) = if s == "+" {
            ("", true)
        } else if let Some(prefix) = s.strip_suffix("++") {
            (prefix, true)
        } else {
            (s, false)
        };
        if trailing_plus {
            key = Some(parse_key("+")?);
        }
        if !rest.is_empty() {
            for raw in rest.split('+') {
                let part = raw.trim();
                if part.is_empty() {
                    return None;
                }
                match part.to_ascii_lowercase().as_str() {
                    "ctrl" | "control" | "cmd" | "command" => command = true,
                    "shift" => shift = true,
                    "alt" => alt = true,
                    _ => {
                        if key.is_some() {
                            return None;
                        }
                        key = Some(parse_key(part)?);
                    }
                }
            }
        }
        Some(Combo { command, shift, alt, key: key? })
    }

    pub fn usable(&self) -> Result<(), &'static str> {
        use egui::Key;
        match self.key {
            Key::Escape => Err("Esc é usado para cancelar e não pode ser atalho."),
            Key::Enter => Err("Enter é usado para confirmar e não pode ser atalho."),
            Key::Tab => Err("Tab é usado para alternar entre objetos e não pode ser atalho."),
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown => {
                Err("As setas movem os objetos e não podem ser usadas como atalho.")
            }
            Key::Space if !self.command && !self.shift && !self.alt => {
                Err("Espaço sem modificador não pode ser atalho.")
            }
            Key::C | Key::X | Key::V if self.command && !self.shift && !self.alt => {
                Err("Ctrl+C, Ctrl+X e Ctrl+V são reservados para copiar, recortar e colar.")
            }
            Key::Z if self.command && self.shift && !self.alt => {
                Err("Ctrl+Shift+Z é reservado para refazer.")
            }
            _ => Ok(()),
        }
    }
}

fn parse_key(raw: &str) -> Option<egui::Key> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(k) = egui::Key::from_name(s) {
        return Some(k);
    }
    let up = s.to_ascii_uppercase();
    if let Some(k) = egui::Key::from_name(&up) {
        return Some(k);
    }
    let mut chars = s.chars();
    if let Some(first) = chars.next() {
        let titled = format!("{}{}", first.to_ascii_uppercase(), chars.as_str().to_ascii_lowercase());
        if let Some(k) = egui::Key::from_name(&titled) {
            return Some(k);
        }
    }
    let low = s.to_ascii_lowercase();
    let alias = match low.as_str() {
        "del" => return Some(egui::Key::Delete),
        "esc" => return Some(egui::Key::Escape),
        "arrowup" => return Some(egui::Key::ArrowUp),
        "arrowdown" => return Some(egui::Key::ArrowDown),
        "arrowleft" => return Some(egui::Key::ArrowLeft),
        "arrowright" => return Some(egui::Key::ArrowRight),
        "pageup" | "pgup" => "PageUp",
        "pagedown" | "pgdn" => "PageDown",
        "+" | "plus" => return egui::Key::from_name("+").or_else(|| egui::Key::from_name("Plus")),
        "-" | "minus" => return egui::Key::from_name("-").or_else(|| egui::Key::from_name("Minus")),
        "=" | "equals" => return egui::Key::from_name("=").or_else(|| egui::Key::from_name("Equals")),
        "openbracket" => "[",
        "closebracket" => "]",
        "opencurlybracket" => "{",
        "closecurlybracket" => "}",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "backslash" => "\\",
        "semicolon" => ";",
        "colon" => ":",
        "quote" => "'",
        "backtick" => "`",
        "pipe" => "|",
        "questionmark" => "?",
        "exclamationmark" => "!",
        _ => return None,
    };
    egui::Key::from_name(alias)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Keymap {
    combos: [Option<Combo>; Action::ALL.len()],
}

impl Default for Keymap {
    fn default() -> Self {
        let mut combos = [None; Action::ALL.len()];
        for a in Action::ALL {
            combos[a.index()] = a.default_combo();
        }
        Keymap { combos }
    }
}

impl Keymap {
    pub fn get(&self, a: Action) -> Option<Combo> {
        self.combos[a.index()]
    }

    pub fn find(&self, c: &Combo) -> Option<Action> {
        Action::ALL.iter().copied().find(|&a| self.combos[a.index()] == Some(*c))
    }

    /// Assign or clear an action's shortcut. Returns the other action that lost
    /// the same combo, if any.
    pub fn set(&mut self, a: Action, c: Option<Combo>) -> Result<Option<Action>, String> {
        if a.fixed() {
            return Err(format!("O atalho de {} é fixo e não pode ser alterado.", a.label()));
        }
        let mut replaced = None;
        if let Some(combo) = c {
            combo.usable().map_err(String::from)?;
            if let Some(other) = self.find(&combo) {
                if other != a {
                    if other.fixed() {
                        return Err(format!("O atalho {} pertence a {} (fixo).", combo.text(), other.label()));
                    }
                    self.combos[other.index()] = None;
                    replaced = Some(other);
                }
            }
        }
        self.combos[a.index()] = c;
        Ok(replaced)
    }

    pub fn reset(&mut self) {
        *self = Keymap::default();
    }

    pub fn from_json(v: &Value) -> Keymap {
        let mut km = Keymap::default();
        let Some(obj) = v.as_object() else { return km };
        for a in Action::ALL {
            let Some(val) = obj.get(a.key()) else { continue };
            let Some(s) = val.as_str() else { continue };
            if s.trim().is_empty() {
                let _ = km.set(a, None);
            } else if let Some(combo) = Combo::parse(s) {
                let _ = km.set(a, Some(combo));
            }
        }
        km
    }

    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        for a in Action::ALL {
            let cur = self.get(a);
            if cur != a.default_combo() {
                let txt = cur.map(|c| c.text()).unwrap_or_default();
                map.insert(a.key().to_string(), Value::String(txt));
            }
        }
        Value::Object(map)
    }
}

pub fn default_bar() -> Vec<Action> {
    vec![Action::New, Action::Open, Action::Save, Action::Undo, Action::Redo]
}

pub fn bar_from_json(v: &Value) -> Vec<Action> {
    let Some(arr) = v.as_array() else { return default_bar() };
    if arr.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for item in arr {
        if let Some(a) = item.as_str().and_then(Action::from_key) {
            if !out.contains(&a) {
                out.push(a);
            }
        }
    }
    if out.is_empty() {
        default_bar()
    } else {
        out
    }
}

pub fn bar_to_json(actions: &[Action]) -> Value {
    Value::Array(actions.iter().map(|a| Value::String(a.key().to_string())).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keys_are_unique_and_valid() {
        let mut seen = std::collections::HashSet::new();
        let mut defaults = Vec::new();
        for (i, a) in Action::ALL.iter().copied().enumerate() {
            assert_eq!(a.index(), i);
            let k = a.key();
            assert!(!k.is_empty() && k.is_ascii());
            assert!(seen.insert(k), "duplicate key {k}");
            assert_eq!(Action::from_key(k), Some(a));
            assert!(!a.label().is_empty());
            assert_eq!(a.icon().chars().count(), 1, "icon for {k} should be 1 symbol");
            if let Some(c) = a.default_combo() {
                assert!(!defaults.contains(&c), "duplicate default combo {:?}", c);
                defaults.push(c);
            }
        }
        assert_eq!(ALL.len(), Action::ALL.len());
    }

    #[test]
    fn parse_and_text_round_trip() {
        let samples = [
            Combo { command: true, shift: true, alt: false, key: egui::Key::G },
            Combo { command: true, shift: false, alt: false, key: egui::Key::S },
            Combo { command: false, shift: false, alt: false, key: egui::Key::Delete },
            Combo { command: false, shift: true, alt: false, key: egui::Key::A },
            Combo { command: false, shift: false, alt: false, key: egui::Key::K },
            Combo { command: false, shift: false, alt: true, key: egui::Key::F4 },
            Combo { command: true, shift: false, alt: false, key: egui::Key::Space },
        ];
        for c in samples {
            let txt = c.text();
            assert_eq!(Combo::parse(&txt), Some(c), "{txt}");
            assert!(c.usable().is_ok(), "{txt}");
        }
        assert_eq!(Combo::parse("shift+ctrl+g"), Some(Combo { command: true, shift: true, alt: false, key: egui::Key::G }));
        assert_eq!(Combo::parse("delete"), Some(Combo { command: false, shift: false, alt: false, key: egui::Key::Delete }));
        assert_eq!(Combo::parse("ALT+k"), Some(Combo { command: false, shift: false, alt: true, key: egui::Key::K }));
        assert_eq!(Combo::parse(""), None);
        assert_eq!(Combo::parse("Ctrl+Shift"), None);
        assert_eq!(Combo::parse("Ctrl+A+B"), None);
        assert_eq!(Combo::parse("Ctrl+NaoExiste"), None);

        // unusable combos
        for bad in [
            Combo { command: false, shift: false, alt: false, key: egui::Key::Escape },
            Combo { command: false, shift: false, alt: false, key: egui::Key::Enter },
            Combo { command: false, shift: false, alt: false, key: egui::Key::Tab },
            Combo { command: false, shift: false, alt: false, key: egui::Key::ArrowLeft },
            Combo { command: false, shift: true, alt: false, key: egui::Key::ArrowUp },
            Combo { command: false, shift: false, alt: false, key: egui::Key::Space },
            Combo { command: true, shift: false, alt: false, key: egui::Key::C },
            Combo { command: true, shift: false, alt: false, key: egui::Key::X },
            Combo { command: true, shift: false, alt: false, key: egui::Key::V },
            Combo { command: true, shift: true, alt: false, key: egui::Key::Z },
        ] {
            assert!(bad.usable().is_err(), "{bad:?} should be refused");
        }
    }

    #[test]
    fn set_with_conflict_and_fixed_actions() {
        let mut km = Keymap::default();
        // stealing Ctrl+S from Save gives it to New and clears Save
        let ctrl_s = Combo::parse("Ctrl+S").unwrap();
        let prev = km.set(Action::New, Some(ctrl_s)).unwrap();
        assert_eq!(prev, Some(Action::Save));
        assert_eq!(km.get(Action::New), Some(ctrl_s));
        assert_eq!(km.get(Action::Save), None);
        assert_eq!(km.find(&ctrl_s), Some(Action::New));

        // fixed actions cannot be changed, and their combos cannot be stolen
        assert!(km.set(Action::Copy, Some(Combo::parse("Ctrl+K").unwrap())).is_err());
        assert!(km.set(Action::Cut, None).is_err());
        assert!(km.set(Action::New, Some(Combo::parse("Ctrl+C").unwrap())).is_err());
        assert!(km.set(Action::New, Some(Combo::parse("Escape").unwrap())).is_err());

        km.reset();
        assert_eq!(km, Keymap::default());
    }

    #[test]
    fn json_round_trip_and_bad_json() {
        let mut km = Keymap::default();
        assert_eq!(km.to_json(), json!({}));

        // swap Save and Open, clear Redo, add a plain letter for Knife
        let ctrl_o = Combo::parse("Ctrl+O").unwrap();
        let ctrl_s = Combo::parse("Ctrl+S").unwrap();
        let k = Combo::parse("K").unwrap();
        km.set(Action::Save, Some(ctrl_o)).unwrap();
        km.set(Action::Open, Some(ctrl_s)).unwrap();
        km.set(Action::Redo, None).unwrap();
        km.set(Action::Knife, Some(k)).unwrap();

        let js = km.to_json();
        let obj = js.as_object().unwrap();
        assert_eq!(obj.len(), 4);
        assert_eq!(obj["salvar"], "Ctrl+O");
        assert_eq!(obj["abrir"], "Ctrl+S");
        assert_eq!(obj["refazer"], "");
        assert_eq!(obj["faca"], "K");
        assert_eq!(Keymap::from_json(&js), km);

        // bad JSON, unknown keys, bad values, fixed actions, duplicates
        assert_eq!(Keymap::from_json(&json!(42)), Keymap::default());
        let messy = json!({
            "nao_existe": "Ctrl+M",
            "novo": "Ctrl+M",
            "medir": "Ctrl+M",
            "salvar": 123,
            "abrir": "Escape",
            "copiar": "Ctrl+K"
        });
        let loaded = Keymap::from_json(&messy);
        assert_eq!(loaded.get(Action::Copy), Action::Copy.default_combo());
        assert_eq!(loaded.get(Action::Save), Action::Save.default_combo());
        assert_eq!(loaded.get(Action::Open), Action::Open.default_combo());
        // duplicate "Ctrl+M" cannot survive on both actions
        let m = Combo::parse("Ctrl+M").unwrap();
        let holders: Vec<Action> = Action::ALL.iter().copied().filter(|&a| loaded.get(a) == Some(m)).collect();
        assert_eq!(holders.len(), 1);
    }

    #[test]
    fn quick_bar_round_trip_and_bad_json() {
        let bar = vec![Action::Save, Action::Knife, Action::ToggleCuts];
        let js = bar_to_json(&bar);
        assert_eq!(bar_from_json(&js), bar);
        // empty list is allowed
        assert_eq!(bar_from_json(&json!([])), Vec::<Action>::new());
        // duplicates and unknown entries are cleaned
        assert_eq!(bar_from_json(&json!(["novo", "novo", "desconhecido", 7, "faca"])), vec![Action::New, Action::Knife]);
        // missing / invalid falls back to default
        assert_eq!(bar_from_json(&json!(null)), default_bar());
        assert_eq!(bar_from_json(&json!("novo")), default_bar());
        assert_eq!(bar_from_json(&json!(["invalido"])), default_bar());
    }
}
