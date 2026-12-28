//! MCP server: `openstitch --mcp` talks the Model Context Protocol over
//! standard input and output (JSON-RPC 2.0, one message per line), so an AI
//! agent (Claude Code and others) can create, inspect, preview and export
//! embroidery designs with the app's own stitch engine.

use crate::doc::*;
use crate::geom::*;
use crate::prims::{ArcKind, Param, Prim};
use crate::{batch, charts, formats, guided, render, shapelib, stitch, svgimp, text, threads, trace, vector};
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use std::path::PathBuf;

const PROTOCOL: &str = "2025-06-18";
/// Limits per design and per request (keep a runaway agent in check).
const MAX_ITEMS: usize = 3000;
const MAX_SVG_BYTES: usize = 2_000_000;
const MAX_POINTS: usize = 5000;
const MAX_TEXT: usize = 500;
const MAX_GUIDES: usize = 50;
const MAX_UNDO: usize = 50;
const MAX_RULER_GUIDES: usize = 100;
const MAX_GUIDE_MM: f64 = 1000.0;

pub struct Server {
    pub items: Vec<Item>,
    pub hoop: Hoop,
    pub name: String,
    /// guide lines pulled from the rulers (kept with the project)
    pub guides: RulerGuides,
    /// thread cut rule (kept with the project)
    pub trims: Trims,
    /// fabric type (kept with the project)
    pub tecido: Tecido,
    /// machine type id ("qualquer" by default)
    pub maquina: String,
    undo: Vec<Vec<Item>>,
    cache: stitch::Cache,
    /// the agent server's link to an open window (None inside the window itself)
    link: Option<crate::agent_link::Client>,
    /// whether the last call went to the window (to tell the agent when it changes)
    last_live: Option<bool>,
}

type R = Result<Vec<Value>, String>;

impl Default for Server {
    fn default() -> Self {
        Server::with_doc(Vec::new(), Hoop { w: 130.0, h: 180.0 }, "Sem título".into())
    }
}

/// Run the server until standard input closes.
pub fn run() -> i32 {
    let mut srv = Server { link: Some(crate::agent_link::Client::default()), ..Server::default() };
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(line) {
            Ok(Value::Array(batch)) => {
                let r: Vec<Value> = batch.iter().filter_map(|m| srv.handle(m)).collect();
                if r.is_empty() {
                    None
                } else {
                    Some(Value::Array(r))
                }
            }
            Ok(msg) => srv.handle(&msg),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("JSON inválido: {e}")}})),
        };
        if let Some(r) = reply {
            if writeln!(out, "{r}").and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    }
    0
}

fn text_content(s: impl Into<String>) -> Value {
    json!({"type": "text", "text": s.into()})
}

impl Server {
    /// Answer one JSON-RPC message (None for notifications).
    pub fn handle(&mut self, msg: &Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(json!({}));
        let id = id?; // notifications (initialized, cancelled...) get no answer
        let result = match method {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or(PROTOCOL);
                let ver = if ["2024-11-05", "2025-03-26", "2025-06-18"].contains(&asked) { asked } else { PROTOCOL };
                Ok(json!({
                    "protocolVersion": ver,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "openstitch", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": INSTRUCTIONS,
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => {
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                let args = if args.is_object() { args } else { json!({}) };
                if !tools().iter().any(|t| t["name"] == name.as_str()) {
                    Err((-32602, format!("ferramenta desconhecida: {name}")))
                } else {
                    Ok(self.dispatch(&name, &args))
                }
            }
            "resources/list" => Ok(json!({"resources": []})),
            "prompts/list" => Ok(json!({"prompts": []})),
            _ => Err((-32601, format!("método não suportado: {method}"))),
        };
        Some(match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, m)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": m}}),
        })
    }

    /// A server working on a given document (the window lends its own).
    pub fn with_doc(items: Vec<Item>, hoop: Hoop, name: String) -> Self {
        Server {
            items,
            hoop,
            name,
            guides: RulerGuides::default(),
            trims: Trims::default(),
            tecido: Tecido::default(),
            maquina: "qualquer".into(),
            undo: Vec::new(),
            cache: stitch::Cache::default(),
            link: None,
            last_live: None,
        }
    }

    /// Give the document back.
    pub fn into_doc(self) -> (Vec<Item>, Hoop, String) {
        (self.items, self.hoop, self.name)
    }

    /// Run a tool here and wrap its answer as an MCP tool result.
    pub fn call_result(&mut self, name: &str, args: &Value) -> Value {
        match self.call(name, args) {
            Ok(content) => json!({"content": content, "isError": false}),
            Err(e) => json!({"content": [text_content(format!("Erro: {e}"))], "isError": true}),
        }
    }

    /// Send a tool call to the open window when there is one that allows the
    /// agent, else run it here; tell the agent when that changes.
    fn dispatch(&mut self, name: &str, args: &Value) -> Value {
        if name == "conexao" {
            let live = self.link.as_mut().map_or(false, |l| l.connected());
            self.last_live = Some(live);
            return json!({"content": [text_content(if live { LIVE_ON } else { LIVE_OFF })], "isError": false});
        }
        let (mut result, live) = match self.link.as_mut().map(|l| l.send(name, args)) {
            Some(crate::agent_link::Sent::Done(v)) => (v, true),
            _ => (self.call_result(name, args), false),
        };
        if self.link.is_some() && self.last_live != Some(live) {
            self.last_live = Some(live);
            if let Some(list) = result.get_mut("content").and_then(|c| c.as_array_mut()) {
                list.push(text_content(if live { LIVE_ON } else { LIVE_OFF }));
            }
        }
        result
    }

    fn checkpoint(&mut self) {
        self.undo.push(self.items.clone());
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
    }

    pub fn runs(&mut self) -> Vec<Run> {
        self.cache.set_tecido(self.tecido);
        stitch::build_runs(&self.items, &mut self.cache, &self.trims)
    }

    /// Call one tool.
    pub fn call(&mut self, name: &str, a: &Value) -> R {
        match name {
            "novo_desenho" => self.t_new(a),
            "abrir" => self.t_open(a),
            "listar_objetos" => self.t_list(),
            "listar_formas" => self.t_list_library(a),
            "excluir_objetos" => self.t_delete(a),
            "mover_objetos" => self.t_move(a),
            "girar_objetos" => self.t_rotate(a),
            "redimensionar_objetos" => self.t_resize(a),
            "espelhar_objetos" => self.t_mirror(a),
            "salvar_projeto" => self.t_save(a),
            "exportar_pes" => self.t_export(a, Some(formats::Format::Pes)),
            "exportar_bordado" => self.t_export(a, None),
            "converter_pasta" => self.t_convert_folder(a),
            "estatisticas" => self.t_stats(),
            "previa" => self.t_preview(a),
            "desfazer" => self.t_undo(),
            "adicionar_svg" => self.t_svg(a),
            "adicionar_forma" => self.t_shape(a),
            "adicionar_texto" => self.t_text(a),
            "definir_costura" => self.t_sewing(a),
            "definir_cor" => self.t_color(a),
            "listar_linhas" => self.t_list_threads(a),
            "listar_cartelas" => self.t_list_charts(),
            "usar_cartela" => self.t_use_chart(a),
            "definir_tecido" => self.t_fabric(a),
            "definir_maquina" => self.t_machine(a),
            "agrupar" => self.t_group(a, true),
            "desagrupar" => self.t_group(a, false),
            "ordem_de_costura" => self.t_order(a),
            "otimizar_ordem" => self.t_optimize(a),
            "alinhar" => self.t_align(a),
            "centralizar" => self.t_center(a),
            "recortar_sobreposicao" => self.t_cut(a),
            "cortar_com_faca" => self.t_knife(a),
            "travar_objetos" => self.t_lock(a),
            "editar_forma" => self.t_edit_shape(a),
            "unir" => self.t_weld(a),
            "intersecao" => self.t_intersect(a),
            "regiao_para_linha" => self.t_region_line(a),
            "linhas_paralelas" => self.t_offset(a),
            "dividir_no_ponto" => self.t_split(a),
            "copiar_espelhado" => self.t_copy(a, "espelhado"),
            "copiar_em_linha" => self.t_copy(a, "linha"),
            "copiar_em_grade" => self.t_copy(a, "grade"),
            "copiar_em_circulo" => self.t_copy(a, "circulo"),
            "padrao_floral" => self.t_floral(a),
            "linhas_guia" => self.t_guides(a),
            "medir" => self.t_measure(a),
            "cortes_de_linha" => self.t_trims(a),
            "ajuda" => Ok(vec![text_content(GUIDE)]),
            "conexao" => Ok(vec![text_content(LIVE_ON)]),
            _ => Err(format!("ferramenta desconhecida: {name}")),
        }
    }

    // ------------------------------------------------------------ helpers

    /// Object numbers (1-based) from `objetos`: a list of numbers or "todos".
    fn targets(&self, a: &Value, default_all: bool) -> Result<Vec<usize>, String> {
        let v = a.get("objetos");
        // "todos" leaves out locked objects, like Ctrl+A in the window
        let all = || (0..self.items.len()).filter(|&i| !self.items[i].locked).collect::<Vec<_>>();
        let out = match v {
            None | Some(Value::Null) if default_all => all(),
            None | Some(Value::Null) => return Err("informe 'objetos' (lista de números de listar_objetos, ou \"todos\")".into()),
            Some(Value::String(s)) if s == "todos" => all(),
            Some(Value::Number(n)) => vec![self.index(n.as_u64().unwrap_or(0))?],
            Some(Value::Array(list)) => {
                let mut o = Vec::new();
                for x in list {
                    let n = x.as_u64().ok_or("'objetos' deve ter apenas números inteiros")?;
                    let i = self.index(n)?;
                    if !o.contains(&i) {
                        o.push(i);
                    }
                }
                o
            }
            _ => return Err("'objetos' deve ser uma lista de números ou \"todos\"".into()),
        };
        if out.is_empty() {
            return Err("nenhum objeto no desenho".into());
        }
        Ok(out)
    }

    fn index(&self, n: u64) -> Result<usize, String> {
        if n == 0 || n as usize > self.items.len() {
            return Err(format!("não existe o objeto {n}; há {} objeto(s) (números de 1 a {})", self.items.len(), self.items.len()));
        }
        Ok(n as usize - 1)
    }

    fn bbox_of(&self, idx: &[usize]) -> BBox {
        let mut b = BBox::empty();
        for &i in idx {
            b.union(&self.items[i].bbox());
        }
        b
    }

    fn transform(&mut self, idx: &[usize], t: &Affine) {
        for &i in idx {
            self.items[i].transform(t);
        }
    }

    fn add(&mut self, new: Vec<Item>) -> Result<Vec<usize>, String> {
        if self.items.len() + new.len() > MAX_ITEMS {
            return Err(format!("limite de {MAX_ITEMS} objetos por desenho"));
        }
        let start = self.items.len();
        self.items.extend(new);
        Ok((start + 1..=self.items.len()).collect())
    }

    fn next_group(&self) -> u32 {
        self.items.iter().filter_map(|i| i.group).max().unwrap_or(0) + 1
    }

    fn summary_line(&self, nums: &[usize]) -> String {
        let list: Vec<String> = nums.iter().map(|n| format!("{n} ({})", self.items[n - 1].name)).collect();
        format!("Objeto(s) criado(s): {}. O desenho tem {} objeto(s).", list.join(", "), self.items.len())
    }

    fn fits(&self, b: &BBox) -> bool {
        let (hw, hh) = (self.hoop.w / 2.0 + 0.01, self.hoop.h / 2.0 + 0.01);
        !b.is_valid() || (b.min.x >= -hw && b.max.x <= hw && b.min.y >= -hh && b.max.y <= hh)
    }

    // ------------------------------------------------------------ document tools

    fn t_new(&mut self, a: &Value) -> R {
        let w = num(a, "largura_bastidor")?.unwrap_or(130.0);
        let h = num(a, "altura_bastidor")?.unwrap_or(180.0);
        if !(30.0..=500.0).contains(&w) || !(30.0..=500.0).contains(&h) {
            return Err("o bastidor deve ter de 30 a 500 mm de cada lado".into());
        }
        self.checkpoint();
        self.items.clear();
        self.guides = RulerGuides::default();
        self.trims = Trims::default();
        self.tecido = Tecido::default();
        self.cache.set_tecido(self.tecido);
        self.hoop = Hoop { w, h };
        self.name = string(a, "nome").unwrap_or_else(|| "Sem título".into());
        let mut msg = format!(
            "Novo desenho \"{}\" num bastidor de {w} × {h} mm. Coordenadas em mm, com (0, 0) no centro do bastidor: x de {} a {}, y de {} a {} (y cresce para baixo).",
            self.name,
            -w / 2.0,
            w / 2.0,
            -h / 2.0,
            h / 2.0
        );
        let m = maquina(&self.maquina);
        if !hoop_fits(m, w, h) {
            msg.push_str(&format!(
                " Atenção: este bastidor é maior que a máquina escolhida ({}, até {:.0} × {:.0} mm).",
                m.nome, m.max_w, m.max_h
            ));
        }
        Ok(vec![text_content(msg)])
    }

    fn t_open(&mut self, a: &Value) -> R {
        let path = resolve(&string(a, "caminho").ok_or("informe 'caminho'")?);
        let add = boolean(a, "adicionar").unwrap_or(false);
        let block_colors: Option<Vec<u8>> = match a.get("cores_blocos") {
            None | Some(Value::Null) => None,
            Some(Value::Array(list)) => {
                let mut v = Vec::with_capacity(list.len());
                for x in list {
                    let c = color(x).map_err(|e| format!("cor inválida em 'cores_blocos' ({x}): {e}"))?;
                    v.push(c);
                }
                Some(v)
            }
            Some(_) => return Err("'cores_blocos' deve ser uma lista de cores (códigos da cartela, 1-64, \"#rrggbb\" ou nomes; veja listar_linhas)".into()),
        };
        let cut_jumps = opt_cut_jumps(a)?;
        let data = std::fs::read(&path).map_err(|e| format!("não foi possível ler {}: {e}", path.display()))?;
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "importado".into());
        let mut hoop = None;
        let mut guides = None;
        let mut trims = None;
        let mut tecido = None;
        let mut linhas = None;
        let mut note = String::new();
        let new: Vec<Item> = if let Some(fmt) = formats::Format::from_ext(&ext) {
            let mut l = formats::read(fmt, &data, cut_jumps)?;
            if let Some(cols) = &block_colors {
                formats::recolor(&mut l.runs, cols);
            }
            if !l.colors_known {
                let list: Vec<String> = l
                    .runs
                    .iter()
                    .enumerate()
                    .map(|(k, r)| format!("{}º {} ({})", k + 1, threads::code(r.color), threads::name(r.color)))
                    .collect();
                note = format!(
                    " O arquivo {} não traz cores ({} bloco(s)); cores usadas: {}. Você pode trocar com 'cores_blocos' ao abrir ou com definir_cor.",
                    fmt.label(),
                    l.runs.len(),
                    list.join(", ")
                );
            }
            let gid = if add { self.next_group() } else { 1 };
            let multi = l.runs.len() > 1;
            l.runs
                .into_iter()
                .enumerate()
                .map(|(k, r)| {
                    let label = if multi { format!("{name} {} ({})", k + 1, threads::name(r.color)) } else { name.clone() };
                    let mut it = Item::stitches(label, vec![r]);
                    it.group = multi.then_some(gid);
                    it
                })
                .collect()
        } else {
            match ext.as_str() {
                "svg" => {
                    let mut items = svgimp::import(&data)?;
                    fit_into(&mut items, self.hoop);
                    items
                }
                "wmf" | "emf" => {
                    let svg = if ext == "wmf" { vector::wmf_to_svg(&data)? } else { vector::emf_to_svg(&data)? };
                    let mut items = svgimp::import(svg.as_bytes())?;
                    fit_into(&mut items, self.hoop);
                    items
                }
                "png" | "jpg" | "jpeg" | "bmp" | "gif" | "tif" | "tiff" | "webp" => {
                    let img = image::load_from_memory(&data).map_err(|e| e.to_string())?.to_rgba8();
                    let mut o = trace::TraceOpts::default();
                    let aspect = img.height() as f64 / img.width().max(1) as f64;
                    o.width_mm = num(a, "largura_mm")?.unwrap_or((self.hoop.w * 0.8).min(self.hoop.h * 0.8 / aspect.max(0.01)).round());
                    if let Some(c) = num(a, "cores")? {
                        o.colors = (c as usize).clamp(1, 12);
                    }
                    let mut items = trace::trace(&img, &o);
                    fit_into(&mut items, self.hoop);
                    items
                }
                "bordado" | "json" => {
                    let p: Project = serde_json::from_slice(&data).map_err(|e| format!("projeto inválido: {e}"))?;
                    hoop = Some(p.hoop);
                    guides = Some(p.guias);
                    trims = Some(p.cortes.clamped());
                    tecido = Some(p.tecido);
                    linhas = Some(p.linhas);
                    p.items
                }
                _ => {
                    let fmts: Vec<String> = formats::Format::ALL.iter().map(|f| format!(".{}", f.ext())).collect();
                    return Err(format!(
                        "tipo de arquivo não suportado (use {}, .svg, .wmf, .emf, .png, .jpg, .bmp, .gif, .tiff, .webp ou .bordado)",
                        fmts.join(", ")
                    ));
                }
            }
        };
        if new.is_empty() {
            return Err("o arquivo não tem nada para bordar".into());
        }
        let mut new = new;
        if add {
            if let Some(l) = &linhas {
                if !l.is_empty() {
                    let mut remap = std::collections::HashMap::new();
                    for (old_slot, linha) in l {
                        let new_slot = threads::slot_for(linha)?;
                        if new_slot != *old_slot {
                            remap.insert(*old_slot, new_slot);
                        }
                    }
                    if !remap.is_empty() {
                        charts::remap_colors(&mut new, &remap);
                    }
                }
            }
        }
        self.checkpoint();
        if !add {
            self.items.clear();
            self.name = name;
            if let Some(h) = hoop {
                self.hoop = h;
            }
            self.guides = guides.unwrap_or_default();
            self.trims = trims.unwrap_or_default();
            self.tecido = tecido.unwrap_or_default();
            self.cache.set_tecido(self.tecido);
            if let Some(l) = linhas {
                threads::load_project(&l);
            }
        }
        for it in &mut new {
            it.touch();
        }
        let nums = self.add(new)?;
        Ok(vec![text_content(format!("{} aberto. {}{note}", path.display(), self.summary_line(&nums)))])
    }

    fn t_list(&mut self) -> R {
        let list: Vec<Value> = self
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let b = it.bbox();
                let cores: Vec<Value> = it
                    .colors()
                    .iter()
                    .map(|&c| {
                        json!({
                            "codigo": c,
                            "codigo_cartela": threads::code(c),
                            "cartela": threads::linha(c).cartela,
                            "nome": threads::name(c),
                        })
                    })
                    .collect();
                let mut o = json!({
                    "numero": i + 1,
                    "nome": it.name,
                    "centro_mm": [round1(b.center().x), round1(b.center().y)],
                    "tamanho_mm": [round1(b.w()), round1(b.h())],
                    "cores": cores,
                });
                if let Some(g) = it.group {
                    o["grupo"] = json!(g);
                }
                if !it.visible {
                    o["visivel"] = json!(false);
                }
                if it.locked {
                    o["travado"] = json!(true);
                }
                match &it.body {
                    Body::Shape(s) => {
                        o["tipo"] = json!("forma");
                        o["costura"] = sew_json(&s.sew, s.is_closed());
                        if let Some(prm) = s.live_param() {
                            o["medidas"] = match prm.prim {
                                Prim::RoundRect { w, h, r } => json!({"forma": "retangulo", "largura": round1(w), "altura": round1(h), "raio_canto": round1(r)}),
                                Prim::Arc { rx, ry, start, end, kind } => json!({"forma": kind.label().to_lowercase(), "largura": round1(rx * 2.0), "altura": round1(ry * 2.0), "angulo_inicial": round1(start), "angulo_final": round1(end)}),
                            };
                        }
                        if !s.guides.is_empty() {
                            o["linhas_orientacao"] = json!(s.guides.iter().map(|g| [round1(g[0].x), round1(g[0].y), round1(g[1].x), round1(g[1].y)]).collect::<Vec<_>>());
                        }
                    }
                    Body::Stitches(r) => {
                        o["tipo"] = json!("pontos");
                        o["pontos"] = json!(r.iter().map(|r| r.segs.iter().map(|s| s.len()).sum::<usize>()).sum::<usize>());
                    }
                }
                o
            })
            .collect();
        let mut head = format!("Bastidor {} × {} mm; {} objeto(s), na ordem de costura.", self.hoop.w, self.hoop.h, self.items.len());
        if !self.guides.is_empty() {
            head.push_str(&format!(" {}", self.guides_line()));
        }
        Ok(vec![text_content(format!("{head}\n{}", serde_json::to_string_pretty(&list).unwrap_or_default()))])
    }

    fn t_delete(&mut self, a: &Value) -> R {
        let mut idx = self.targets(a, false)?;
        self.checkpoint();
        idx.sort_unstable_by(|a, b| b.cmp(a));
        for i in &idx {
            self.items.remove(*i);
        }
        Ok(vec![text_content(format!("{} objeto(s) excluído(s); restam {}. Os números dos objetos seguintes mudaram.", idx.len(), self.items.len()))])
    }

    fn t_move(&mut self, a: &Value) -> R {
        let idx = self.targets(a, false)?;
        let b = self.bbox_of(&idx);
        let (dx, dy) = match (num(a, "centro_x")?, num(a, "centro_y")?) {
            (None, None) => (num(a, "dx")?.unwrap_or(0.0), num(a, "dy")?.unwrap_or(0.0)),
            (cx, cy) => (cx.map_or(0.0, |x| x - b.center().x), cy.map_or(0.0, |y| y - b.center().y)),
        };
        self.checkpoint();
        self.transform(&idx, &Affine::translate(dx, dy));
        Ok(vec![text_content(format!("{} objeto(s) movido(s) {:.1} mm em x e {:.1} mm em y.", idx.len(), dx, dy))])
    }

    fn t_rotate(&mut self, a: &Value) -> R {
        let idx = self.targets(a, false)?;
        let deg = num(a, "graus")?.ok_or("informe 'graus'")?;
        let c = self.bbox_of(&idx).center();
        let c = p(num(a, "centro_x")?.unwrap_or(c.x), num(a, "centro_y")?.unwrap_or(c.y));
        self.checkpoint();
        self.transform(&idx, &Affine::rotate_about(c, deg.to_radians()));
        Ok(vec![text_content(format!("{} objeto(s) girado(s) {deg}° (horário) em torno de ({:.1}, {:.1}).", idx.len(), c.x, c.y))])
    }

    fn t_resize(&mut self, a: &Value) -> R {
        let idx = self.targets(a, false)?;
        let b = self.bbox_of(&idx);
        if !b.is_valid() {
            return Err("os objetos não têm tamanho".into());
        }
        let keep = boolean(a, "manter_proporcao").unwrap_or(true);
        let (mut sx, mut sy) = match num(a, "escala")? {
            Some(s) => (s, s),
            None => (1.0, 1.0),
        };
        if let Some(w) = num(a, "largura")? {
            sx = w / b.w().max(0.01);
            if keep {
                sy = sx;
            }
        }
        if let Some(h) = num(a, "altura")? {
            sy = h / b.h().max(0.01);
            if keep && num(a, "largura")?.is_none() {
                sx = sy;
            }
        }
        if !(0.01..=100.0).contains(&sx) || !(0.01..=100.0).contains(&sy) {
            return Err("escala fora do limite (0,01 a 100)".into());
        }
        self.checkpoint();
        self.transform(&idx, &Affine::scale_about(b.center(), sx, sy));
        let nb = self.bbox_of(&idx);
        Ok(vec![text_content(format!("Novo tamanho: {:.1} × {:.1} mm.", nb.w(), nb.h()))])
    }

    fn t_mirror(&mut self, a: &Value) -> R {
        let idx = self.targets(a, false)?;
        let c = self.bbox_of(&idx).center();
        let (sx, sy) = match string(a, "eixo").as_deref() {
            Some("vertical") => (1.0, -1.0),
            Some("horizontal") | None => (-1.0, 1.0),
            Some(o) => return Err(format!("eixo \"{o}\" desconhecido: use \"horizontal\" (troca esquerda e direita) ou \"vertical\" (troca cima e baixo)")),
        };
        self.checkpoint();
        self.transform(&idx, &Affine::scale_about(c, sx, sy));
        Ok(vec![text_content(format!("{} objeto(s) espelhado(s).", idx.len()))])
    }

    fn t_save(&mut self, a: &Value) -> R {
        let path = out_path(a, "bordado")?;
        let p = Project {
            format: "bordado-1".into(),
            hoop: self.hoop,
            items: self.items.clone(),
            guias: self.guides.clone(),
            cortes: self.trims,
            linhas: threads::custom_used(&charts::used_colors(&self.items)),
            tecido: self.tecido,
        };
        let data = serde_json::to_vec_pretty(&p).map_err(|e| e.to_string())?;
        std::fs::write(&path, data).map_err(|e| format!("não foi possível gravar {}: {e}", path.display()))?;
        Ok(vec![text_content(format!("Projeto salvo em {} (abre no OpenStitch para continuar editando).", path.display()))])
    }

    fn t_export(&mut self, a: &Value, forced: Option<formats::Format>) -> R {
        if self.items.is_empty() {
            return Err("o desenho está vazio".into());
        }
        let writable_list = || -> String {
            formats::Format::ALL.iter().copied().filter(|f| f.can_write()).map(|f| f.ext()).collect::<Vec<_>>().join(", ")
        };
        let fmt = match forced {
            Some(f) => f,
            None => {
                let raw = string(a, "caminho").ok_or("informe 'caminho' (onde gravar o arquivo de bordado)")?;
                let path_fmt = resolve(&raw).extension().and_then(|e| formats::Format::from_ext(&e.to_string_lossy()));
                match a.get("formato") {
                    None | Some(Value::Null) => path_fmt.unwrap_or(formats::Format::Pes),
                    Some(Value::String(s)) => {
                        let f = formats::Format::from_ext(s).ok_or_else(|| format!("formato \"{s}\" desconhecido: use {}", writable_list()))?;
                        if let Some(ef) = path_fmt {
                            if ef != f {
                                return Err(format!("a extensão .{} de 'caminho' não combina com 'formato' \"{}\"", ef.ext(), f.ext()));
                            }
                        }
                        f
                    }
                    Some(_) => return Err(format!("'formato' deve ser um texto: {}", writable_list())),
                }
            }
        };
        if !fmt.can_write() {
            return Err(format!("o formato {} só pode ser aberto (não é gravado); use: {}", fmt.label(), writable_list()));
        }
        let marcar_cortes = opt_bool(a, "marcar_cortes")?.unwrap_or(true);
        let saltos_corte = opt_cut_jumps(a)?;
        let path = out_path(a, fmt.ext())?;
        let runs = self.runs();
        let st = stitch::stats(&runs);
        if st.stitches == 0 {
            return Err("o desenho não gerou pontos (verifique a costura dos objetos)".into());
        }
        let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| self.name.clone());
        let dst = formats::DstOpts { marcar_cortes, saltos_corte };
        let data = formats::write(fmt, &runs, &name, &dst)?;
        std::fs::write(&path, data).map_err(|e| format!("não foi possível gravar {}: {e}", path.display()))?;
        let mut msg = format!("{} gravado em {}: {} pontos, {} cor(es), {:.1} × {:.1} mm.", fmt.label(), path.display(), st.stitches, st.colors, st.bbox.w(), st.bbox.h());
        if !self.fits(&st.bbox) {
            msg.push_str(&format!(" Atenção: o desenho passa do bastidor de {} × {} mm.", self.hoop.w, self.hoop.h));
        }
        if let Some(w) = formats::warning(fmt, &runs) {
            msg.push_str(&format!(" Atenção: {w}"));
        }
        if !fmt.has_colors() {
            let list: Vec<String> = runs.iter().enumerate().map(|(k, r)| format!("{}º {} ({})", k + 1, threads::code(r.color), threads::name(r.color))).collect();
            msg.push_str(&format!(" O formato {} não guarda as cores; ordem das linhas na máquina: {}.", fmt.label(), list.join(", ")));
        }
        Ok(vec![text_content(msg)])
    }

    fn t_convert_folder(&mut self, a: &Value) -> R {
        let raw_dir = string(a, "pasta").ok_or("informe 'pasta' (caminho da pasta com os arquivos de bordado)")?;
        let dir = resolve(&raw_dir);
        let raw_fmt = string(a, "formato").ok_or("informe 'formato' (formato de saída, ex.: dst, pes, jef)")?;
        let writable_list = || -> String {
            formats::Format::ALL.iter().copied().filter(|f| f.can_write()).map(|f| f.ext()).collect::<Vec<_>>().join(", ")
        };
        let to = formats::Format::from_ext(&raw_fmt)
            .ok_or_else(|| format!("formato \"{raw_fmt}\" desconhecido: use {}", writable_list()))?;
        if !to.can_write() {
            return Err(format!("o formato {} só pode ser aberto (não é gravado); use: {}", to.label(), writable_list()));
        }
        let marcar_cortes = opt_bool(a, "marcar_cortes")?.unwrap_or(true);
        let saltos_corte = opt_cut_jumps(a)?;
        let dst = formats::DstOpts { marcar_cortes, saltos_corte };
        let report = batch::convert_folder(&dir, to, &dst)?;
        let mut msg = report.summary();
        let failed: Vec<String> = report
            .items
            .iter()
            .filter_map(|it| {
                let err = it.error.as_deref()?;
                let name = it.source.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| it.source.display().to_string());
                Some(format!("- {name}: {err}"))
            })
            .collect();
        if !failed.is_empty() {
            msg.push_str("\nNão convertidos:\n");
            msg.push_str(&failed.join("\n"));
        }
        Ok(vec![text_content(msg)])
    }

    fn t_stats(&mut self) -> R {
        let runs = self.runs();
        let st = stitch::stats(&runs);
        let minutes = st.stitches as f64 / 600.0 + st.colors.saturating_sub(1) as f64 * 0.5;
        let cores: Vec<Value> = runs
            .iter()
            .enumerate()
            .map(|(k, r)| {
                json!({
                    "ordem": k + 1,
                    "codigo": r.color,
                    "codigo_cartela": threads::code(r.color),
                    "cartela": threads::linha(r.color).cartela,
                    "nome": threads::name(r.color),
                    "pontos": r.segs.iter().map(|s| s.len()).sum::<usize>(),
                })
            })
            .collect();
        let v = json!({
            "pontos": st.stitches,
            "blocos_de_cor": st.colors,
            "trocas_de_linha": st.colors.saturating_sub(1),
            "cortes": st.jumps,
            "cortes_de_linha": {
                "quando": self.trims.quando.key(),
                "descricao": self.trims.quando.label(),
                "minimo_mm": round1(self.trims.minimo_mm),
            },
            "tamanho_mm": if st.bbox.is_valid() { json!([round1(st.bbox.w()), round1(st.bbox.h())]) } else { json!([0, 0]) },
            "area_mm": if st.bbox.is_valid() { json!({"x_min": round1(st.bbox.min.x), "x_max": round1(st.bbox.max.x), "y_min": round1(st.bbox.min.y), "y_max": round1(st.bbox.max.y)}) } else { json!(null) },
            "bastidor_mm": [self.hoop.w, self.hoop.h],
            "cabe_no_bastidor": self.fits(&st.bbox),
            "tecido": self.tecido.id(),
            "maquina": self.maquina,
            "tempo_estimado_min": minutes.ceil(),
            "cores_em_ordem": cores,
        });
        Ok(vec![text_content(serde_json::to_string_pretty(&v).unwrap_or_default())])
    }

    fn t_preview(&mut self, a: &Value) -> R {
        let width = num(a, "largura_px")?.unwrap_or(800.0).clamp(200.0, 2000.0) as u32;
        let realistic = opt_bool(a, "realista")?.unwrap_or(true);
        let thread_mm = num(a, "espessura_linha_mm")?.unwrap_or(render::THREAD_MM);
        if !(render::THREAD_RANGE.0..=render::THREAD_RANGE.1).contains(&thread_mm) {
            return Err(format!("'espessura_linha_mm' deve ficar entre {} e {} mm", render::THREAD_RANGE.0, render::THREAD_RANGE.1));
        }
        let shine_pct = num(a, "brilho")?.unwrap_or(100.0);
        if !(0.0..=200.0).contains(&shine_pct) {
            return Err("'brilho' deve ficar entre 0 e 200 (%)".into());
        }
        let light_deg = num(a, "luz_graus")?.unwrap_or(315.0);
        let cuts = opt_bool(a, "cortes")?.unwrap_or(false);
        let jumps = opt_bool(a, "saltos")?.unwrap_or(false);
        let picture = match a.get("imagem_fundo") {
            None | Some(Value::Null) => None,
            Some(bg) if bg.is_object() => {
                let raw_path = match bg.get("caminho") {
                    Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
                    Some(_) => return Err("'imagem_fundo.caminho' deve ser um texto com o caminho da imagem".into()),
                    None => return Err("informe 'imagem_fundo.caminho' (caminho da imagem PNG ou JPG)".into()),
                };
                let path = resolve(&raw_path);
                let data = std::fs::read(&path).map_err(|e| format!("não foi possível ler {}: {e}", path.display()))?;
                let img = image::load_from_memory(&data)
                    .map_err(|e| format!("não foi possível abrir a imagem {}: {e}", path.display()))?
                    .to_rgba8();
                if img.width() == 0 || img.height() == 0 {
                    return Err("a imagem de fundo está vazia".into());
                }
                let aspect = img.height() as f64 / img.width() as f64;
                let width_mm = match num(bg, "largura_mm")? {
                    Some(w) if w <= 0.0 || w > 1000.0 => return Err("'imagem_fundo.largura_mm' deve ficar entre 0 e 1000 mm".into()),
                    Some(w) => w,
                    None => (self.hoop.w * 0.9).min(self.hoop.h * 0.9 / aspect.max(0.01)),
                };
                let cx = num(bg, "centro_x")?.unwrap_or(0.0);
                let cy = num(bg, "centro_y")?.unwrap_or(0.0);
                let opacity = num(bg, "opacidade")?.unwrap_or(0.5);
                if !(0.05..=1.0).contains(&opacity) {
                    return Err("'imagem_fundo.opacidade' deve ficar entre 0,05 e 1".into());
                }
                let above = opt_bool(bg, "por_cima")?.unwrap_or(false);
                Some(render::Picture { img, center: p(cx, cy), width_mm, opacity, above })
            }
            Some(_) => return Err("'imagem_fundo' deve ser um objeto com 'caminho' e opções da imagem de fundo".into()),
        };
        let runs = self.runs();
        let st = stitch::stats(&runs);
        let hoop_area = BBox { min: p(-self.hoop.w / 2.0 - 5.0, -self.hoop.h / 2.0 - 5.0), max: p(self.hoop.w / 2.0 + 5.0, self.hoop.h / 2.0 + 5.0) };
        let area = match string(a, "area").as_deref() {
            Some("bastidor") => hoop_area,
            _ if st.bbox.is_valid() => {
                let m = (st.bbox.w().max(st.bbox.h()) * 0.06).max(2.0);
                BBox { min: st.bbox.min - p(m, m), max: st.bbox.max + p(m, m) }
            }
            _ => hoop_area,
        };
        let look = render::Look { thread_mm, shine: shine_pct / 100.0, light_deg }.clamped();
        let img = render::render(
            &runs,
            &render::View { area, width_px: width, realistic, hoop: Some((self.hoop.w, self.hoop.h)), look, cuts, jumps, picture },
        );
        let png = render::png(&img);
        let mut note = format!("Prévia {}×{} px: {} pontos, {} cor(es), {:.1} × {:.1} mm.", img.width(), img.height(), st.stitches, st.colors, st.bbox.w().max(0.0), st.bbox.h().max(0.0));
        if cuts {
            let n_cuts = render::cut_points(&stitch::to_stream(&runs)).len();
            note.push_str(&format!(" Cortes marcados: {n_cuts}."));
        }
        if string(a, "salvar_em").is_some() {
            let path = out_path_key(a, "salvar_em", "png")?;
            std::fs::write(&path, &png).map_err(|e| format!("não foi possível gravar {}: {e}", path.display()))?;
            note.push_str(&format!(" Imagem gravada em {}.", path.display()));
        }
        Ok(vec![json!({"type": "image", "data": base64(&png), "mimeType": "image/png"}), text_content(note)])
    }

    fn t_undo(&mut self) -> R {
        match self.undo.pop() {
            Some(prev) => {
                self.items = prev;
                for it in &mut self.items {
                    it.touch();
                }
                Ok(vec![text_content(format!("Desfeito. O desenho tem {} objeto(s).", self.items.len()))])
            }
            None => Err("nada para desfazer".into()),
        }
    }

    // ------------------------------------------------------------ creation tools

    fn t_svg(&mut self, a: &Value) -> R {
        let svg = string(a, "svg").ok_or("informe 'svg' (o texto do desenho SVG)")?;
        if svg.len() > MAX_SVG_BYTES {
            return Err(format!("SVG grande demais (máximo {} KB)", MAX_SVG_BYTES / 1000));
        }
        let mut items = svgimp::import(svg.as_bytes())?;
        let mut b = BBox::empty();
        for it in &items {
            b.union(&it.bbox());
        }
        if let Some(w) = num(a, "largura_mm")? {
            if w <= 0.0 || w > 1000.0 {
                return Err("'largura_mm' deve ficar entre 0 e 1000".into());
            }
            let s = w / b.w().max(0.01);
            for it in &mut items {
                it.transform(&Affine::scale_about(b.center(), s, s));
            }
        }
        let mut b = BBox::empty();
        for it in &items {
            b.union(&it.bbox());
        }
        let (cx, cy) = (num(a, "centro_x")?, num(a, "centro_y")?);
        if cx.is_some() || cy.is_some() {
            let t = Affine::translate(cx.map_or(0.0, |x| x - b.center().x), cy.map_or(0.0, |y| y - b.center().y));
            for it in &mut items {
                it.transform(&t);
            }
        }
        let prefix = string(a, "nome");
        let mut notes = Vec::new();
        if let Some(c) = a.get("costura").filter(|c| c.is_object()) {
            for it in &mut items {
                if let Body::Shape(sh) = &mut it.body {
                    notes.extend(apply_sewing(sh, c)?);
                }
            }
        }
        if let Some(pfx) = &prefix {
            let n = items.len();
            for (k, it) in items.iter_mut().enumerate() {
                it.name = if n > 1 { format!("{pfx} {}", k + 1) } else { pfx.clone() };
            }
        }
        if boolean(a, "agrupar").unwrap_or(false) && items.len() > 1 {
            let g = self.next_group();
            for it in &mut items {
                it.group = Some(g);
            }
        }
        self.checkpoint();
        let nums = self.add(items)?;
        let mut msg = self.summary_line(&nums);
        let nb = self.bbox_of(&nums.iter().map(|n| n - 1).collect::<Vec<_>>());
        msg.push_str(&format!(" Área ocupada: x {:.1} a {:.1}, y {:.1} a {:.1} mm.", nb.min.x, nb.max.x, nb.min.y, nb.max.y));
        if !self.fits(&nb) {
            msg.push_str(" Atenção: passa do bastidor.");
        }
        for n in dedup(notes) {
            msg.push_str(&format!(" {n}"));
        }
        Ok(vec![text_content(msg)])
    }

    fn t_list_library(&mut self, a: &Value) -> R {
        let lib = shapelib::Library::load();
        let cat = string(a, "categoria").map(|c| shapelib::fold(&c));
        let cats = lib.categories();
        if let Some(c) = &cat {
            if !cats.iter().any(|x| &x.0 == c || shapelib::fold(&x.1) == *c) {
                return Err(format!("categoria \"{c}\" não existe; há: {}", cats.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join(", ")));
            }
        }
        let cat = cat.map(|c| cats.iter().find(|x| x.0 == c || shapelib::fold(&x.1) == c).map(|x| x.0.clone()).unwrap_or(c));
        let found = lib.search(cat.as_deref(), &string(a, "busca").unwrap_or_default());
        let mut by_cat: Vec<Value> = Vec::new();
        for (k, label) in &cats {
            let list: Vec<Value> = found
                .iter()
                .map(|&i| &lib.entries[i])
                .filter(|e| &e.cat == k)
                .map(|e| {
                    let mut o = json!({"nome": e.key, "titulo": e.label});
                    if e.items.len() > 1 {
                        o["pecas"] = json!(e.items.len());
                    }
                    if e.file.is_some() {
                        o["sua"] = json!(true);
                    }
                    o
                })
                .collect();
            if !list.is_empty() {
                by_cat.push(json!({"categoria": k, "titulo": label, "formas": list}));
            }
        }
        let out = json!({
            "total": found.len(),
            "categorias": by_cat,
            "pasta_do_usuario": lib.user_dir.as_ref().map(|d| d.display().to_string()),
            "uso": "adicionar_forma com tipo = o nome (ou categoria/nome). Tamanho padrão: lado maior 40 mm; 'largura' ou 'altura' sozinhas mantêm a proporção.",
            "problemas": lib.problems,
        });
        Ok(vec![text_content(serde_json::to_string_pretty(&out).unwrap_or_default())])
    }

    /// adicionar_forma with a shape of the library.
    fn t_library_shape(&mut self, a: &Value, name: &str) -> R {
        let lib = shapelib::Library::load();
        let Some(e) = lib.find(name) else {
            let like: Vec<String> = lib.search(None, name).into_iter().take(8).map(|i| lib.entries[i].key.clone()).collect();
            let mut msg = format!("tipo \"{name}\" desconhecido: use retangulo, elipse, circulo, arco, leque, corda, poligono, estrela, linha, curva ou o nome de uma forma da biblioteca (veja listar_formas)");
            if !like.is_empty() {
                msg.push_str(&format!(". Parecidas: {}", like.join(", ")));
            }
            return Err(msg);
        };
        let x = num(a, "x")?.unwrap_or(0.0);
        let y = num(a, "y")?.unwrap_or(0.0);
        let w = num(a, "largura")?;
        let h = num(a, "altura")?;
        let rot = num(a, "rotacao")?.unwrap_or(0.0);
        if w.is_some_and(|v| v <= 0.0 || v > 1000.0) || h.is_some_and(|v| v <= 0.0 || v > 1000.0) {
            return Err("'largura' e 'altura' devem ficar entre 0 e 1000 mm".into());
        }
        let mut b = BBox::empty();
        e.items.iter().for_each(|i| b.union(&i.bbox()));
        let aspect = b.h() / b.w().max(1e-6);
        let wh = match (w, h) {
            (Some(w), Some(h)) => Some((w, h)),
            (Some(w), None) => Some((w, w * aspect)),
            (None, Some(h)) => Some((h / aspect.max(1e-6), h)),
            (None, None) => None,
        };
        let c = p(x, y);
        let mut items = e.place(c, shapelib::DEFAULT_SIZE_MM, wh);
        let mut notes = Vec::new();
        let t = Affine::rotate_about(c, rot.to_radians());
        let many = items.len() > 1;
        let custom = string(a, "nome");
        for (k, it) in items.iter_mut().enumerate() {
            if rot != 0.0 {
                it.transform(&t);
            }
            if let Body::Shape(sh) = &mut it.body {
                notes.extend(apply_sewing(sh, a)?);
            }
            if let Some(n) = &custom {
                it.name = if many { format!("{n} {}", k + 1) } else { n.clone() };
            }
        }
        if many {
            let g = self.next_group();
            for it in &mut items {
                it.group = Some(g);
            }
        }
        let label = e.label.clone();
        self.checkpoint();
        let nums = self.add(items)?;
        let mut msg = self.summary_line(&nums);
        if many {
            msg.push_str(&format!(" \"{label}\" tem {} peças, agrupadas.", nums.len()));
        }
        let nb = self.bbox_of(&nums.iter().map(|n| n - 1).collect::<Vec<_>>());
        msg.push_str(&format!(" Tamanho {:.1} × {:.1} mm.", nb.w(), nb.h()));
        if !self.fits(&nb) {
            msg.push_str(" Atenção: passa do bastidor.");
        }
        for n in dedup(notes) {
            msg.push_str(&format!(" {n}"));
        }
        Ok(vec![text_content(msg)])
    }

    fn t_shape(&mut self, a: &Value) -> R {
        let kind = string(a, "tipo").ok_or("informe 'tipo': retangulo, elipse, poligono, estrela, linha, curva ou o nome de uma forma da biblioteca (listar_formas)")?;
        const KINDS: [&str; 10] = ["retangulo", "elipse", "circulo", "arco", "leque", "corda", "poligono", "estrela", "linha", "curva"];
        if !KINDS.contains(&kind.as_str()) {
            return self.t_library_shape(a, &kind);
        }
        let x = num(a, "x")?.unwrap_or(0.0);
        let y = num(a, "y")?.unwrap_or(0.0);
        let w = num(a, "largura")?.unwrap_or(20.0);
        let h = num(a, "altura")?.unwrap_or(w);
        let rot = num(a, "rotacao")?.unwrap_or(0.0);
        if w <= 0.0 || h <= 0.0 || w > 1000.0 || h > 1000.0 {
            return Err("'largura' e 'altura' devem ficar entre 0 e 1000 mm".into());
        }
        let c = p(x, y);
        let pts = || -> Result<Vec<P>, String> {
            let list = a.get("pontos").and_then(|v| v.as_array()).ok_or("informe 'pontos': [[x, y], [x, y], ...] em mm")?;
            if list.len() > MAX_POINTS {
                return Err(format!("no máximo {MAX_POINTS} pontos"));
            }
            list.iter()
                .map(|q| {
                    let q = q.as_array().filter(|q| q.len() == 2).ok_or("cada ponto deve ser [x, y]")?;
                    Ok(p(q[0].as_f64().ok_or("coordenada não numérica")?, q[1].as_f64().ok_or("coordenada não numérica")?))
                })
                .collect()
        };
        let smooth = boolean(a, "suave").unwrap_or(kind == "curva");
        // rectangles and arcs keep their measures, so editar_forma can change them later
        let mut param: Option<Param> = None;
        let (path, default_name) = match kind.as_str() {
            "retangulo" => {
                let r = num(a, "raio_canto")?.unwrap_or(0.0);
                if r < 0.0 {
                    return Err("'raio_canto' não pode ser negativo".into());
                }
                let r = r.min(w.min(h) / 2.0);
                let prm = Param::new(Prim::RoundRect { w, h, r }, c);
                param = Some(prm);
                (prm.build(), if r > 0.0 { "Retângulo arredondado" } else { "Retângulo" })
            }
            "arco" | "leque" | "corda" => {
                let k = ArcKind::parse(&kind).unwrap_or(ArcKind::Fan);
                let start = num(a, "angulo_inicial")?.unwrap_or(180.0);
                let end = num(a, "angulo_final")?.unwrap_or(0.0);
                let prm = Param::new(Prim::Arc { rx: w / 2.0, ry: h / 2.0, start, end, kind: k }, c);
                param = Some(prm);
                (prm.build(), k.label())
            }
            "elipse" | "circulo" => (ellipse_path(c, w / 2.0, h / 2.0), "Elipse"),
            "estrela" => {
                let n = num(a, "pontas")?.unwrap_or(5.0).clamp(3.0, 40.0) as usize;
                let inner = num(a, "raio_interno")?.unwrap_or(0.45).clamp(0.05, 0.95);
                let v: Vec<P> = (0..2 * n)
                    .map(|k| {
                        let t = -std::f64::consts::FRAC_PI_2 + k as f64 * std::f64::consts::PI / n as f64;
                        let r = if k % 2 == 0 { 1.0 } else { inner };
                        c + p(t.cos() * w / 2.0 * r, t.sin() * h / 2.0 * r)
                    })
                    .collect();
                (SubPath { nodes: v.into_iter().map(Node::corner).collect(), closed: true }, "Estrela")
            }
            "poligono" => {
                let v = pts()?;
                if v.len() < 3 {
                    return Err("um polígono precisa de pelo menos 3 pontos".into());
                }
                (through(&v, true, smooth), "Polígono")
            }
            "linha" | "curva" => {
                let v = pts()?;
                if v.len() < 2 {
                    return Err("uma linha precisa de pelo menos 2 pontos".into());
                }
                let closed = boolean(a, "fechado").unwrap_or(false);
                (through(&v, closed, smooth), if kind == "linha" { "Linha" } else { "Curva" })
            }
            o => return Err(format!("tipo \"{o}\" desconhecido: use retangulo, elipse, arco, leque, corda, poligono, estrela, linha ou curva")),
        };
        let mut path = path;
        if rot != 0.0 {
            let ctr = if matches!(kind.as_str(), "retangulo" | "elipse" | "circulo" | "estrela" | "arco" | "leque" | "corda") { c } else { centroid(&path) };
            let t = Affine::rotate_about(ctr, rot.to_radians());
            path.transform(&t);
            if let Some(prm) = &mut param {
                prm.place = prm.place.then(&t);
            }
        }
        let closed = path.closed;
        let mut sew = Sewing::default();
        if closed {
            sew.line = LineKind::None;
            sew.dir_mode = DirMode::Auto;
        } else {
            sew.fill = FillKind::None;
        }
        let mut sh = Shape::new(vec![path], sew);
        sh.param = param;
        let notes = apply_sewing(&mut sh, a)?;
        let name = string(a, "nome").unwrap_or_else(|| format!("{default_name} {}", self.items.len() + 1));
        self.checkpoint();
        let nums = self.add(vec![Item::shape(name, sh)])?;
        let mut msg = self.summary_line(&nums);
        let b = self.items[nums[0] - 1].bbox();
        if !self.fits(&b) {
            msg.push_str(" Atenção: passa do bastidor.");
        }
        for n in notes {
            msg.push_str(&format!(" {n}"));
        }
        Ok(vec![text_content(msg)])
    }

    fn t_text(&mut self, a: &Value) -> R {
        let txt = string(a, "texto").ok_or("informe 'texto'")?;
        if txt.trim().is_empty() || txt.chars().count() > MAX_TEXT {
            return Err(format!("o texto deve ter de 1 a {MAX_TEXT} caracteres"));
        }
        let size = num(a, "tamanho_mm")?.unwrap_or(10.0);
        if !(2.0..=300.0).contains(&size) {
            return Err("'tamanho_mm' (altura das maiúsculas) deve ficar entre 2 e 300".into());
        }
        let fonts = text::find_fonts();
        let font = match string(a, "fonte") {
            Some(f) => {
                let f = f.to_lowercase();
                fonts.iter().find(|p| p.file_stem().map_or(false, |s| s.to_string_lossy().to_lowercase().contains(&f))).cloned().ok_or(format!("fonte \"{f}\" não encontrada neste computador"))?
            }
            None => ["notosans-bold", "dejavusans-bold", "liberationsans-bold", "bold", ""]
                .iter()
                .find_map(|want| fonts.iter().find(|p| p.file_stem().map_or(false, |s| s.to_string_lossy().to_lowercase().contains(want))).cloned())
                .ok_or("nenhuma fonte encontrada neste computador")?,
        };
        let at = p(num(a, "x")?.unwrap_or(0.0), num(a, "y")?.unwrap_or(0.0));
        let spacing = num(a, "espacamento")?.unwrap_or(0.0);
        let shapes = text::text_shapes(&font, &txt, size, spacing, at)?;
        if shapes.is_empty() {
            return Err("a fonte não tem esses caracteres".into());
        }
        let mut notes = Vec::new();
        let g = self.next_group();
        let mut items = Vec::new();
        for (name, mut sh) in shapes {
            notes.extend(apply_sewing(&mut sh, a)?);
            let mut it = Item::shape(name, sh);
            it.group = Some(g);
            items.push(it);
        }
        self.checkpoint();
        let nums = self.add(items)?;
        let b = self.bbox_of(&nums.iter().map(|n| n - 1).collect::<Vec<_>>());
        let mut msg = format!(
            "Texto criado com a fonte {}: objetos {} a {} (agrupados), {:.1} × {:.1} mm.",
            font.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
            nums[0],
            nums[nums.len() - 1],
            b.w(),
            b.h()
        );
        if !self.fits(&b) {
            msg.push_str(" Atenção: passa do bastidor.");
        }
        for n in dedup(notes) {
            msg.push_str(&format!(" {n}"));
        }
        Ok(vec![text_content(msg)])
    }

    fn t_sewing(&mut self, a: &Value) -> R {
        let idx = self.targets(a, false)?;
        let mut work: Vec<(usize, Shape)> = Vec::new();
        for &i in &idx {
            match &self.items[i].body {
                Body::Shape(sh) => work.push((i, sh.clone())),
                Body::Stitches(_) => return Err(format!("o objeto {} é um bordado pronto (pontos); só a cor dele pode mudar (definir_cor)", i + 1)),
            }
        }
        let mut notes = Vec::new();
        for (_, sh) in &mut work {
            notes.extend(apply_sewing(sh, a)?);
        }
        self.checkpoint();
        for (i, sh) in work {
            self.items[i].body = Body::Shape(sh);
            self.items[i].touch();
        }
        let mut msg = format!("Costura atualizada em {} objeto(s).", idx.len());
        for n in dedup(notes) {
            msg.push_str(&format!(" {n}"));
        }
        Ok(vec![text_content(msg)])
    }

    fn t_color(&mut self, a: &Value) -> R {
        let idx = self.targets(a, false)?;
        let c = color(a.get("cor").ok_or("informe 'cor' (código da cartela em uso, 1-64 da cartela clássica, \"#rrggbb\" ou nome da linha)")?)?;
        let which = string(a, "alvo").unwrap_or_else(|| "auto".into());
        self.checkpoint();
        for &i in &idx {
            match &mut self.items[i].body {
                Body::Shape(sh) => {
                    let fill_on = sh.sew.fill != FillKind::None && sh.is_closed();
                    match which.as_str() {
                        "preenchimento" => sh.sew.fill_color = c,
                        "linha" | "contorno" => sh.sew.line_color = c,
                        "ambos" => {
                            sh.sew.fill_color = c;
                            sh.sew.line_color = c;
                        }
                        _ if fill_on => sh.sew.fill_color = c,
                        _ => sh.sew.line_color = c,
                    }
                }
                Body::Stitches(runs) => {
                    for r in runs {
                        r.color = c;
                    }
                }
            }
            self.items[i].touch();
        }
        Ok(vec![text_content(format!("Cor {} ({}) aplicada a {} objeto(s).", threads::code(c), threads::name(c), idx.len()))])
    }

    fn t_list_threads(&self, a: &Value) -> R {
        let chart = match string(a, "cartela") {
            Some(key) => charts::find(&key).ok_or_else(|| {
                let avail: Vec<String> = charts::all().into_iter().map(|c| format!("{} ({})", c.nome, c.id)).collect();
                format!("cartela \"{key}\" não encontrada; disponíveis: {} (veja listar_cartelas)", avail.join(", "))
            })?,
            None => charts::current(),
        };
        let mut s = format!("Cartela: {} (id: {})\nOrigem: {}\n{} linha(s) (código, nome, cor):\n", chart.nome, chart.id, chart.origem, chart.linhas.len());
        for l in &chart.linhas {
            s.push_str(&format!("{}  {}  #{:02x}{:02x}{:02x}\n", l.codigo, l.nome, l.rgb[0], l.rgb[1], l.rgb[2]));
        }
        s.push_str("Use o código em 'cor', 'cor_preenchimento' ou 'cor_linha' (ex.: \"OC012\" na OpenColours, ou 1 a 64 para a cartela clássica). Um \"#rrggbb\" vira a linha mais próxima da cartela em uso.");
        Ok(vec![text_content(s)])
    }

    fn t_list_charts(&self) -> R {
        let all = charts::all();
        let cur = charts::current();
        let mut s = format!("Cartelas disponíveis ({}):\n", all.len());
        for c in &all {
            let built = if c.fixa { " (do programa)" } else { "" };
            let active = if c.id == cur.id { " [em uso]" } else { "" };
            s.push_str(&format!("- {} (id: {}){} — {} cores — origem: {}{}\n", c.nome, c.id, built, c.linhas.len(), c.origem, active));
        }
        s.push_str("Use usar_cartela para trocar a cartela em uso (com converter=true para trocar as cores já usadas no desenho).");
        Ok(vec![text_content(s)])
    }

    fn t_use_chart(&mut self, a: &Value) -> R {
        let key = string(a, "cartela").ok_or("informe 'cartela' (nome ou id; veja listar_cartelas)")?;
        let convert = opt_bool(a, "converter")?.unwrap_or(false);
        let chart = charts::set_current(&key)?;
        if !convert {
            return Ok(vec![text_content(format!(
                "Cartela em uso: {} ({} cores). As cores já usadas no desenho continuam como estão; para trocá-las pelas mais próximas desta cartela, use usar_cartela com converter=true.",
                chart.nome,
                chart.linhas.len()
            ))]);
        }
        let before = self.items.clone();
        let pairs = match charts::convert_colors(&mut self.items, &chart) {
            Ok(p) => p,
            Err(e) => {
                self.items = before;
                return Err(e);
            }
        };
        if pairs.is_empty() {
            self.items = before;
            return Ok(vec![text_content(format!("Cartela em uso: {} ({} cores). O desenho não tem cores para trocar.", chart.nome, chart.linhas.len()))]);
        }
        let after = std::mem::replace(&mut self.items, before);
        self.checkpoint();
        self.items = after;
        let list: Vec<String> = pairs.iter().map(|&(old, new)| format!("{} → {}", threads::label(old), threads::label(new))).collect();
        Ok(vec![text_content(format!(
            "Cartela em uso: {} ({} cores). {} cores trocadas: {}.",
            chart.nome,
            chart.linhas.len(),
            pairs.len(),
            list.join(", ")
        ))])
    }

    fn t_fabric(&mut self, a: &Value) -> R {
        let Some(raw) = string(a, "tecido") else {
            let mut s = format!("Tecido atual: {} ({}).\nTipos disponíveis:\n", self.tecido.nome(), self.tecido.id());
            for t in Tecido::ALL {
                let mark = if t == self.tecido { " [atual]" } else { "" };
                s.push_str(&format!("- {} ({}): {}{}\n", t.nome(), t.id(), t.dica(), mark));
            }
            return Ok(vec![text_content(s)]);
        };
        let Some(t) = Tecido::from_id(&raw) else {
            let ids: Vec<&str> = Tecido::ALL.iter().map(|t| t.id()).collect();
            return Err(format!("tecido \"{raw}\" desconhecido: use {}", ids.join(", ")));
        };
        self.tecido = t;
        self.cache.set_tecido(t);
        Ok(vec![text_content(format!("Tecido definido: {} ({}) — {}", t.nome(), t.id(), t.dica()))])
    }

    fn t_machine(&mut self, a: &Value) -> R {
        let Some(raw) = string(a, "maquina") else {
            let cur = maquina(&self.maquina);
            let mut s = format!("Máquina atual: {} ({}).\nTipos disponíveis:\n", cur.nome, cur.id);
            for m in &MAQUINAS {
                let mark = if m.id == cur.id { " [atual]" } else { "" };
                s.push_str(&format!("- {} ({}): {}{}\n", m.nome, m.id, m.dica, mark));
            }
            return Ok(vec![text_content(s)]);
        };
        let low = raw.to_lowercase();
        let Some(m) = MAQUINAS.iter().find(|m| m.id.eq_ignore_ascii_case(&raw) || m.nome.to_lowercase() == low) else {
            let ids: Vec<&str> = MAQUINAS.iter().map(|m| m.id).collect();
            return Err(format!("máquina \"{raw}\" desconhecida: use {}", ids.join(", ")));
        };
        self.maquina = m.id.to_string();
        let mut msg = format!("Máquina definida: {} ({}) — {}", m.nome, m.id, m.dica);
        if !hoop_fits(m, self.hoop.w, self.hoop.h) {
            msg.push_str(&format!(
                " Atenção: o bastidor atual ({} × {} mm) é maior que a máquina escolhida ({}, até {:.0} × {:.0} mm).",
                self.hoop.w, self.hoop.h, m.nome, m.max_w, m.max_h
            ));
        }
        Ok(vec![text_content(msg)])
    }

    fn t_cut(&mut self, a: &Value) -> R {
        let targets = self.targets(a, false)?;
        let cutters = match a.get("por") {
            None | Some(Value::Null) => None,
            Some(_) => Some(self.targets(&json!({"objetos": a["por"]}), false)?),
        };
        let overlap = num(a, "sobreposicao")?.unwrap_or(crate::boolean::DEFAULT_OVERLAP);
        if !(0.0..=5.0).contains(&overlap) {
            return Err("'sobreposicao' deve ficar entre 0 e 5 mm".into());
        }
        let before = self.items.clone();
        let (changed, covered) = crate::boolean::cut_items(&mut self.items, &targets, cutters.as_deref(), overlap);
        if changed.is_empty() {
            let why = if covered.is_empty() {
                "nenhum objeto informado tem peças costuradas depois dele por cima (só objetos depois na ordem de costura recortam; formas abertas e bordados prontos não entram)"
            } else {
                "os objetos estão totalmente cobertos; exclua-os em vez de recortar"
            };
            return Err(format!("nada foi recortado: {why}"));
        }
        let after = std::mem::replace(&mut self.items, before);
        self.checkpoint();
        self.items = after;
        let list = |v: &[usize]| v.iter().map(|i| (i + 1).to_string()).collect::<Vec<_>>().join(", ");
        let mut msg = format!("Recortado(s): {} (ficou {overlap:.1} mm por baixo das peças de cima). Os números não mudaram.", list(&changed));
        if !covered.is_empty() {
            msg.push_str(&format!(" Totalmente cobertos (não mexidos; pode excluir): {}.", list(&covered)));
        }
        Ok(vec![text_content(msg)])
    }

    /// Run an editing operation with one undo step; nothing changes on error.
    fn op(&mut self, f: impl FnOnce(&mut Vec<Item>) -> Result<String, String>) -> R {
        let before = self.items.clone();
        match f(&mut self.items) {
            Ok(msg) => {
                if self.items.len() > MAX_ITEMS {
                    self.items = before;
                    return Err(format!("limite de {MAX_ITEMS} objetos por desenho"));
                }
                let after = std::mem::replace(&mut self.items, before);
                self.checkpoint();
                self.items = after;
                Ok(vec![text_content(msg)])
            }
            Err(e) => {
                self.items = before;
                Err(e)
            }
        }
    }

    fn t_lock(&mut self, a: &Value) -> R {
        let on = boolean(a, "travar").unwrap_or(true);
        // unlocking "todos" must reach the locked ones too
        let idx = match a.get("objetos") {
            Some(Value::String(s)) if s == "todos" => (0..self.items.len()).collect(),
            _ => self.targets(a, false)?,
        };
        self.op(|items| {
            let n = crate::ops::set_locked(items, &idx, on);
            Ok(if on {
                format!("{n} objeto(s) travado(s): na janela não podem ser escolhidos nem movidos, e \"todos\" deixa-os de fora. Os números não mudaram.")
            } else {
                format!("{n} objeto(s) destravado(s).")
            })
        })
    }

    fn t_edit_shape(&mut self, a: &Value) -> R {
        let idx = self.targets(a, false)?;
        let r = num(a, "raio_canto")?;
        let start = num(a, "angulo_inicial")?;
        let end = num(a, "angulo_final")?;
        let kind = match string(a, "tipo_arco") {
            Some(s) => Some(ArcKind::parse(&s).ok_or("'tipo_arco' deve ser arco, leque ou corda")?),
            None => None,
        };
        if r.is_none() && start.is_none() && end.is_none() && kind.is_none() {
            return Err("informe pelo menos uma medida: raio_canto, angulo_inicial, angulo_final ou tipo_arco".into());
        }
        if r.is_some_and(|r| r < 0.0) {
            return Err("'raio_canto' não pode ser negativo".into());
        }
        self.op(|items| {
            let mut done = Vec::new();
            for &i in &idx {
                let n = i + 1;
                let Body::Shape(sh) = &mut items[i].body else {
                    return Err(format!("o objeto {n} é de pontos, não uma forma"));
                };
                let Some(mut prm) = sh.live_param() else {
                    return Err(format!("o objeto {n} não tem medidas editáveis (só retângulos e arcos que não tiveram os pontos mudados à mão)"));
                };
                let max_r = prm.max_radius();
                match &mut prm.prim {
                    Prim::RoundRect { r: rr, .. } => {
                        if start.is_some() || end.is_some() || kind.is_some() {
                            return Err(format!("o objeto {n} é um retângulo: use raio_canto"));
                        }
                        if let Some(v) = r {
                            *rr = v.min(max_r);
                        }
                        done.push(format!("{n}: raio dos cantos {:.1} mm", *rr));
                    }
                    Prim::Arc { start: s, end: e, kind: k, .. } => {
                        if r.is_some() {
                            return Err(format!("o objeto {n} é um arco: use angulo_inicial, angulo_final ou tipo_arco"));
                        }
                        if let Some(v) = start {
                            *s = v;
                        }
                        if let Some(v) = end {
                            *e = v;
                        }
                        if let Some(v) = kind {
                            *k = v;
                        }
                        done.push(format!("{n}: {} de {:.0}° a {:.0}°", k.label(), *s, *e));
                    }
                }
                sh.set_param(prm);
                items[i].touch();
            }
            Ok(format!("Medidas mudadas — {}.", done.join("; ")))
        })
    }

    fn t_weld(&mut self, a: &Value) -> R {
        let idx = self.targets(a, false)?;
        self.op(|items| {
            let before = items.len();
            let i = crate::ops::weld(items, &idx)?;
            Ok(format!("Formas unidas no objeto {} (com a costura dele). Agora há {} objeto(s) ({} a menos): confira os números com listar_objetos.", i + 1, items.len(), before - items.len()))
        })
    }

    fn t_intersect(&mut self, a: &Value) -> R {
        let idx = self.targets(a, false)?;
        self.op(|items| {
            let i = crate::ops::intersect(items, &idx)?;
            Ok(format!("Ficou só a área comum, no objeto {}. Agora há {} objeto(s): confira os números com listar_objetos.", i + 1, items.len()))
        })
    }

    fn t_region_line(&mut self, a: &Value) -> R {
        let idx = self.targets(a, false)?;
        self.op(|items| match crate::ops::region_to_line(items, &idx) {
            0 => Err("nenhum dos objetos é uma forma fechada com preenchimento".into()),
            n => Ok(format!("{n} região(ões) viraram só o contorno costurado (ponto corrido na cor do preenchimento, se não tinham contorno).")),
        })
    }

    fn t_offset(&mut self, a: &Value) -> R {
        let idx = self.targets(a, false)?;
        let d = num(a, "distancia")?.unwrap_or(2.0);
        let count = num(a, "quantidade")?.unwrap_or(1.0);
        if !(0.2..=100.0).contains(&d) {
            return Err("'distancia' deve ficar entre 0,2 e 100 mm".into());
        }
        if !(1.0..=20.0).contains(&count) {
            return Err("'quantidade' deve ficar entre 1 e 20".into());
        }
        let inside = match string(a, "lado").as_deref() {
            None | Some("fora") => false,
            Some("dentro") => true,
            Some(o) => return Err(format!("'lado' deve ser \"fora\" ou \"dentro\", não \"{o}\"")),
        };
        self.op(|items| {
            let v = crate::ops::offset_lines(items, &idx, if inside { -d } else { d }, count as usize)?;
            let list: Vec<String> = v.iter().map(|i| (i + 1).to_string()).collect();
            Ok(format!("{} linha(s) paralela(s) criada(s), costuradas logo depois da forma: objeto(s) {}. Os números dos objetos seguintes mudaram.", v.len(), list.join(", ")))
        })
    }

    fn t_split(&mut self, a: &Value) -> R {
        let it = self.index(num(a, "objeto")?.ok_or("informe 'objeto' (número)")? as u64)?;
        let line = num(a, "linha")?.unwrap_or(1.0) as usize;
        let point = num(a, "ponto")?.ok_or("informe 'ponto' (número do ponto na linha, a partir de 1)")? as usize;
        if line == 0 || point == 0 {
            return Err("'linha' e 'ponto' começam em 1".into());
        }
        self.op(|items| match crate::ops::split_at_node(items, it, line - 1, point - 1)? {
            Some(n) => Ok(format!("Linha dividida: a segunda metade virou o objeto {} (os seguintes mudaram de número).", n + 1)),
            None => Ok("Contorno aberto no ponto escolhido (o preenchimento virou linha).".into()),
        })
    }

    fn t_copy(&mut self, a: &Value, kind: &str) -> R {
        let idx = self.targets(a, false)?;
        let b = self.bbox_of(&idx);
        if !b.is_valid() {
            return Err("os objetos estão vazios".into());
        }
        let count = |k: &str, def: f64, max: f64| -> Result<usize, String> {
            let n = num(a, k)?.unwrap_or(def);
            if n < 1.0 || n > max {
                return Err(format!("'{k}' deve ficar entre 1 e {max}"));
            }
            Ok(n as usize)
        };
        let gap = num(a, "espaco")?.unwrap_or(2.0);
        let ts = match kind {
            "espelhado" => {
                let side = match string(a, "lado") {
                    None => crate::arrange::Side::Right,
                    Some(s) => crate::arrange::Side::parse(&s).ok_or("'lado' deve ser direita, esquerda, abaixo ou acima")?,
                };
                vec![crate::arrange::mirror(&b, side, gap)]
            }
            "linha" => crate::arrange::line(&b, count("quantidade", 3.0, 100.0)? + 1, gap, num(a, "angulo")?.unwrap_or(0.0)),
            "grade" => crate::arrange::grid(&b, count("linhas", 2.0, 50.0)?, count("colunas", 2.0, 50.0)?, gap, num(a, "espaco_vertical")?.unwrap_or(gap)),
            _ => {
                let r = num(a, "raio")?.unwrap_or(30.0);
                let rx = num(a, "raio_x")?.unwrap_or(r);
                let ry = num(a, "raio_y")?.unwrap_or(r);
                if rx < 1.0 || ry < 1.0 {
                    return Err("o raio deve ter pelo menos 1 mm".into());
                }
                let n = count("quantidade", 6.0, 100.0)?;
                if n < 2 {
                    return Err("'quantidade' em círculo conta o original: use 2 ou mais".into());
                }
                crate::arrange::around(&b, n, rx, ry, boolean(a, "girar").unwrap_or(true))
            }
        };
        if ts.is_empty() {
            return Err("nenhuma cópia com esses valores".into());
        }
        let fits = {
            let mut all = b;
            for t in &ts {
                let mut tb = BBox::empty();
                for q in [b.min, p(b.max.x, b.min.y), b.max, p(b.min.x, b.max.y)] {
                    tb.add(t.apply(q));
                }
                all.union(&tb);
            }
            self.fits(&all)
        };
        self.op(|items| {
            let v = crate::ops::add_copies(items, &idx, &ts);
            let first = v.first().map_or(0, |x| x + 1);
            let last = v.last().map_or(0, |x| x + 1);
            let mut msg = format!("{} cópia(s) criada(s) no fim da ordem de costura: objetos {first} a {last}.", ts.len());
            if !fits {
                msg.push_str(" Atenção: parte das cópias ficou fora do bastidor.");
            }
            Ok(msg)
        })
    }

    fn t_floral(&mut self, a: &Value) -> R {
        let idx = self.targets(a, false)?;
        let petals = num(a, "petalas")?.unwrap_or(6.0);
        if !(2.0..=48.0).contains(&petals) {
            return Err("'petalas' deve ficar entre 2 e 48".into());
        }
        let d = num(a, "distancia")?.unwrap_or(0.0);
        let weld = boolean(a, "unir").unwrap_or(true);
        self.op(|items| {
            let v = crate::ops::floral(items, &idx, petals as usize, d, weld)?;
            Ok(if v.len() == 1 && weld {
                format!("Flor de {petals:.0} pétalas unida numa forma: objeto {}. Confira os números com listar_objetos.", v[0] + 1)
            } else {
                format!("Flor de {petals:.0} pétalas: {} cópia(s) criada(s) no fim da ordem de costura.", v.len())
            })
        })
    }

    fn t_knife(&mut self, a: &Value) -> R {
        let line: Vec<P> = match a.get("linha").or_else(|| a.get("pontos")) {
            Some(Value::Array(v)) if v.len() == 4 && v.iter().all(|x| x.is_number()) => {
                let n: Vec<f64> = v.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect();
                vec![p(n[0], n[1]), p(n[2], n[3])]
            }
            Some(Value::Array(v)) => v
                .iter()
                .map(|q| match q.as_array().map(|c| c.iter().filter_map(|x| x.as_f64()).collect::<Vec<_>>()) {
                    Some(c) if c.len() == 2 => Ok(p(c[0], c[1])),
                    _ => Err("cada ponto da linha deve ser [x, y]".to_string()),
                })
                .collect::<Result<_, _>>()?,
            _ => return Err("informe 'linha' como [x1, y1, x2, y2] (mm) ou uma lista de pontos [[x, y], ...]".into()),
        };
        if line.len() < 2 || line.len() > 200 {
            return Err("a linha da faca precisa de 2 a 200 pontos".into());
        }
        let targets = match a.get("objetos") {
            None | Some(Value::Null) => (0..self.items.len()).collect(),
            Some(_) => self.targets(a, false)?,
        };
        let mut plan: Vec<(usize, Vec<Shape>)> = Vec::new();
        for i in targets {
            if let Body::Shape(sh) = &self.items[i].body {
                if let Some(parts) = crate::boolean::knife(sh, &line) {
                    plan.push((i, parts));
                }
            }
        }
        if plan.is_empty() {
            return Err("a faca não cortou nada: a linha precisa atravessar o objeto de um lado ao outro, começando e terminando fora dele".into());
        }
        self.checkpoint();
        plan.sort_by_key(|p| std::cmp::Reverse(p.0));
        let mut report = Vec::new();
        for (i, parts) in plan {
            let base = self.items[i].name.clone();
            let group = self.items[i].group;
            let n = parts.len();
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
            report.push((i, n));
        }
        report.reverse();
        // numbers after earlier cuts shift: say where each piece ended up
        let mut shift = 0;
        let lines: Vec<String> = report
            .iter()
            .map(|&(i, n)| {
                let first = i + shift + 1;
                shift += n - 1;
                format!("objeto {} → pedaços {}–{}", i + 1, first, first + n - 1)
            })
            .collect();
        Ok(vec![text_content(format!("Cortado: {}. Cada pedaço fica com a costura do original. Os números dos objetos seguintes mudaram; use listar_objetos.", lines.join("; ")))])
    }

    fn t_group(&mut self, a: &Value, on: bool) -> R {
        let idx = self.targets(a, false)?;
        self.checkpoint();
        let g = self.next_group();
        for &i in &idx {
            self.items[i].group = if on { Some(g) } else { None };
        }
        Ok(vec![text_content(if on { format!("{} objeto(s) agrupado(s) (grupo {g}).", idx.len()) } else { format!("{} objeto(s) desagrupado(s).", idx.len()) })])
    }

    fn t_order(&mut self, a: &Value) -> R {
        if let Some(list) = a.get("ordem").and_then(|v| v.as_array()) {
            let mut order = Vec::new();
            for x in list {
                let i = self.index(x.as_u64().ok_or("'ordem' deve ter apenas números")?)?;
                if order.contains(&i) {
                    return Err(format!("o objeto {} aparece duas vezes em 'ordem'", i + 1));
                }
                order.push(i);
            }
            if order.len() != self.items.len() {
                return Err(format!("'ordem' deve listar todos os {} objetos, cada um uma vez", self.items.len()));
            }
            self.checkpoint();
            let mut slots: Vec<Option<Item>> = std::mem::take(&mut self.items).into_iter().map(Some).collect();
            self.items = order.iter().map(|&i| slots[i].take().unwrap()).collect();
            return Ok(vec![text_content("Nova ordem de costura aplicada.")]);
        }
        let idx = if a.get("objetos").is_some_and(|v| !v.is_null()) {
            self.targets(a, false)?
        } else {
            vec![self.index(num(a, "objeto")?.ok_or("informe 'objeto' (ou 'objetos') e 'posicao', ou 'ordem' com todos os números")? as u64)?]
        };
        let n = self.items.len();
        let pos = match a.get("posicao") {
            Some(Value::String(s)) if s == "primeiro" => 0,
            Some(Value::String(s)) if s == "ultimo" => n,
            Some(Value::Number(k)) => (k.as_u64().unwrap_or(1).clamp(1, n as u64) - 1) as usize,
            _ => return Err("'posicao' deve ser \"primeiro\", \"ultimo\" ou um número".into()),
        };
        self.checkpoint();
        let new = crate::ops::place_at(&mut self.items, &idx, pos);
        if new.len() == 1 {
            Ok(vec![text_content(format!("O objeto agora é costurado na posição {} de {n}.", new[0] + 1))])
        } else {
            Ok(vec![text_content(format!(
                "{} objetos agora são costurados juntos nas posições {} a {} de {n}.",
                new.len(),
                new[0] + 1,
                new[new.len() - 1] + 1
            ))])
        }
    }

    fn t_optimize(&mut self, a: &Value) -> R {
        let used = charts::used_colors(&self.items);
        let order: Vec<u8> = match a.get("cores") {
            None | Some(Value::Null) => crate::ops::color_order(&self.items),
            Some(Value::Array(list)) => {
                let mut v = Vec::with_capacity(list.len());
                for x in list {
                    let c = match_used_color(&used, x).map_err(|e| format!("cor inválida em 'cores' ({x}): {e}"))?;
                    v.push(c);
                }
                v
            }
            Some(_) => return Err("'cores' deve ser uma lista de cores (códigos da cartela, 1-64, \"#rrggbb\" ou nomes; veja listar_linhas)".into()),
        };
        let before = self.runs().len();
        let prev = self.items.clone();
        let Some(overlaps) = crate::ops::group_by_color(&mut self.items, &order) else {
            return Ok(vec![text_content(format!("A ordem já estava agrupada por cor ({before} bloco(s) de cor); nada mudou."))]);
        };
        let after_items = std::mem::replace(&mut self.items, prev);
        self.checkpoint();
        self.items = after_items;
        let after = self.runs().len();
        let mut msg = format!("Ordem agrupada por cor: {before} → {after} blocos de cor (a ordem dentro de cada cor foi mantida).");
        if overlaps > 0 {
            msg.push_str(&format!(" Atenção: {overlaps} objeto(s) sobreposto(s) podem ter mudado de frente para trás; confira na prévia."));
        }
        Ok(vec![text_content(msg)])
    }

    fn t_align(&mut self, a: &Value) -> R {
        let idx = self.targets(a, false)?;
        let mode = string(a, "modo").ok_or("informe 'modo': esquerda, direita, topo, base, centro_horizontal ou centro_vertical")?;
        let all = self.bbox_of(&idx);
        self.checkpoint();
        for &i in &idx {
            let b = self.items[i].bbox();
            let (dx, dy) = match mode.as_str() {
                "esquerda" => (all.min.x - b.min.x, 0.0),
                "direita" => (all.max.x - b.max.x, 0.0),
                "topo" => (0.0, all.min.y - b.min.y),
                "base" => (0.0, all.max.y - b.max.y),
                "centro_horizontal" => (all.center().x - b.center().x, 0.0),
                "centro_vertical" => (0.0, all.center().y - b.center().y),
                o => return Err(format!("modo \"{o}\" desconhecido")),
            };
            self.items[i].transform(&Affine::translate(dx, dy));
        }
        Ok(vec![text_content(format!("{} objeto(s) alinhado(s) ({mode}).", idx.len()))])
    }

    fn t_center(&mut self, a: &Value) -> R {
        let idx = self.targets(a, true)?;
        let b = self.bbox_of(&idx);
        if !b.is_valid() {
            return Err("nada para centralizar".into());
        }
        self.checkpoint();
        let c = b.center();
        self.transform(&idx, &Affine::translate(-c.x, -c.y));
        Ok(vec![text_content(format!("{} objeto(s) centralizado(s) no bastidor.", idx.len()))])
    }

    // ------------------------------------------------------------ rulers and measures

    fn guides_line(&self) -> String {
        if self.guides.is_empty() {
            return "Nenhuma linha-guia.".into();
        }
        let list = |v: &[f64]| if v.is_empty() { "nenhuma".to_string() } else { v.iter().map(|x| format!("{}", (x * 100.0).round() / 100.0)).collect::<Vec<_>>().join(", ") };
        format!("Linhas-guia: verticais em x = {}; horizontais em y = {} (mm).", list(&self.guides.x), list(&self.guides.y))
    }

    fn t_guides(&mut self, a: &Value) -> R {
        let action = string(a, "acao").unwrap_or_else(|| "listar".into());
        let read = |key: &str| -> Result<Vec<f64>, String> {
            let bad = || format!("'{key}' deve ser um número ou uma lista de números (mm)");
            match a.get(key) {
                None | Some(Value::Null) => Ok(Vec::new()),
                Some(Value::Number(n)) => Ok(vec![n.as_f64().filter(|v| v.is_finite()).ok_or_else(bad)?]),
                Some(Value::Array(l)) => l.iter().map(|v| v.as_f64().filter(|v| v.is_finite()).ok_or_else(bad)).collect(),
                _ => Err(bad()),
            }
        };
        let (vx, vy) = (read("verticais")?, read("horizontais")?);
        match action.as_str() {
            "listar" => {}
            "adicionar" => {
                if vx.is_empty() && vy.is_empty() {
                    return Err("informe 'verticais' (posições x) e/ou 'horizontais' (posições y), em mm a partir do centro do bastidor".into());
                }
                if vx.iter().chain(&vy).any(|v| v.abs() > MAX_GUIDE_MM) {
                    return Err(format!("as linhas-guia ficam a no máximo {MAX_GUIDE_MM} mm do centro"));
                }
                let mut g = self.guides.clone();
                for (list, new) in [(&mut g.x, &vx), (&mut g.y, &vy)] {
                    for &v in new {
                        let v = (v * 100.0).round() / 100.0;
                        if !list.iter().any(|x| (x - v).abs() < 0.01) {
                            list.push(v);
                        }
                    }
                    list.sort_by(|a, b| a.partial_cmp(b).unwrap());
                }
                if g.x.len() + g.y.len() > MAX_RULER_GUIDES {
                    return Err(format!("limite de {MAX_RULER_GUIDES} linhas-guia por desenho"));
                }
                self.guides = g;
            }
            "remover" => {
                let mut missing = Vec::new();
                for (list, gone, axis) in [(&mut self.guides.x, &vx, "x"), (&mut self.guides.y, &vy, "y")] {
                    for &v in gone {
                        match list.iter().position(|x| (x - v).abs() <= 0.5) {
                            Some(i) => {
                                list.remove(i);
                            }
                            None => missing.push(format!("{axis} = {v}")),
                        }
                    }
                }
                if !missing.is_empty() {
                    return Err(format!("não há linha-guia em {}. {}", missing.join(", "), self.guides_line()));
                }
            }
            "limpar" => self.guides = RulerGuides::default(),
            o => return Err(format!("ação \"{o}\" desconhecida: use listar, adicionar, remover ou limpar")),
        }
        Ok(vec![text_content(self.guides_line())])
    }

    fn t_measure(&mut self, a: &Value) -> R {
        let point = |key: &str| -> Result<Option<P>, String> {
            match a.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::Array(l)) if l.len() == 2 => match (l[0].as_f64(), l[1].as_f64()) {
                    (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Ok(Some(p(x, y))),
                    _ => Err(format!("'{key}' deve ser [x, y] em mm")),
                },
                _ => Err(format!("'{key}' deve ser [x, y] em mm")),
            }
        };
        let line = |a: P, b: P| {
            let (d, ang) = crate::measure::measure(a, b);
            format!("{:.1} mm a {:.1}° (0° = para a direita, positivo no sentido do relógio); Δx {:+.1} mm, Δy {:+.1} mm", d, ang, b.x - a.x, b.y - a.y)
        };
        if a.get("objetos").is_some() {
            let idx = self.targets(a, false)?;
            let name = |i: usize| format!("{} ({})", i + 1, self.items[i].name);
            return match idx.as_slice() {
                [i] => {
                    let b = self.items[*i].bbox();
                    Ok(vec![text_content(format!(
                        "Objeto {}: {:.1} × {:.1} mm, centro ({:.1}, {:.1}); bordas: esquerda {:.1}, direita {:.1}, topo {:.1}, base {:.1} mm.",
                        name(*i),
                        b.w(),
                        b.h(),
                        b.center().x,
                        b.center().y,
                        b.min.x,
                        b.max.x,
                        b.min.y,
                        b.max.y
                    ))])
                }
                [i, j] => {
                    let (b1, b2) = (self.items[*i].bbox(), self.items[*j].bbox());
                    let gap_x = (b2.min.x - b1.max.x).max(b1.min.x - b2.max.x);
                    let gap_y = (b2.min.y - b1.max.y).max(b1.min.y - b2.max.y);
                    let gap = |g: f64, axis: &str| if g >= 0.0 { format!("{g:.1} mm de espaço na {axis}") } else { format!("sobrepostos {:.1} mm na {axis}", -g) };
                    Ok(vec![text_content(format!(
                        "Do centro de {} ao centro de {}: {}.\nEntre as bordas: {}; {}.",
                        name(*i),
                        name(*j),
                        line(b1.center(), b2.center()),
                        gap(gap_x, "horizontal"),
                        gap(gap_y, "vertical")
                    ))])
                }
                _ => Err("informe 1 objeto (tamanho e bordas) ou 2 objetos (distância entre eles)".into()),
            };
        }
        match (point("de")?, point("ate")?) {
            (Some(a), Some(b)) => Ok(vec![text_content(format!("De ({:.1}, {:.1}) até ({:.1}, {:.1}): {}.", a.x, a.y, b.x, b.y, line(a, b)))]),
            _ => Err("informe 'de' e 'ate' (pontos [x, y] em mm) ou 'objetos' (1 ou 2 números)".into()),
        }
    }

    fn t_trims(&mut self, a: &Value) -> R {
        let quando = match a.get("quando") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(TrimWhen::from_key(s).ok_or_else(|| format!("'quando' inválido (\"{s}\"): use \"sempre\", \"entre_objetos\" ou \"nunca\""))?),
            Some(_) => return Err("'quando' deve ser um texto: \"sempre\", \"entre_objetos\" ou \"nunca\"".into()),
        };
        let min_mm = match num(a, "minimo_mm")? {
            Some(v) if !(TRIM_MIN_RANGE.0..=TRIM_MIN_RANGE.1).contains(&v) => {
                return Err(format!("'minimo_mm' deve ficar entre {} e {} mm", TRIM_MIN_RANGE.0, TRIM_MIN_RANGE.1));
            }
            v => v,
        };
        let mut changed = false;
        let mut next = self.trims;
        if let Some(q) = quando {
            next.quando = q;
            changed = true;
        }
        if let Some(m) = min_mm {
            next.minimo_mm = m;
            changed = true;
        }
        if changed {
            self.trims = next.clamped();
        }
        let runs = self.runs();
        let st = stitch::stats(&runs);
        let rule = if self.trims.quando == TrimWhen::Never {
            format!("{} (\"{}\")", self.trims.quando.label(), self.trims.quando.key())
        } else {
            format!("{} (\"{}\"), salto mínimo {:.1} mm", self.trims.quando.label(), self.trims.quando.key(), self.trims.minimo_mm)
        };
        let prefix = if changed { "Cortes de linha atualizados" } else { "Cortes de linha" };
        Ok(vec![text_content(format!("{prefix}: {rule}. Cortes no desenho atual: {}.", st.jumps))])
    }
}

// ------------------------------------------------------------ sewing

/// Apply the sewing keys present in `a` to a shape. Returns notes for the agent.
fn apply_sewing(sh: &mut Shape, a: &Value) -> Result<Vec<String>, String> {
    let mut notes = Vec::new();
    let closed = sh.is_closed();
    let s = &mut sh.sew;
    if let Some(v) = string(a, "preenchimento") {
        s.fill = match v.as_str() {
            "nenhum" => FillKind::None,
            "tatami" | "preenchimento" => FillKind::Tatami,
            "cetim" => FillKind::Satin,
            o => return Err(format!("preenchimento \"{o}\" desconhecido: use nenhum, tatami ou cetim")),
        };
        if s.fill != FillKind::None && !closed {
            notes.push("Objetos abertos (linhas) não têm preenchimento; use 'linha'.".to_string());
        }
    }
    if let Some(v) = string(a, "linha") {
        s.line = match v.as_str() {
            "nenhuma" => LineKind::None,
            "corrido" => LineKind::Running,
            "triplo" => LineKind::Triple,
            "cetim" => LineKind::Satin,
            o => return Err(format!("linha \"{o}\" desconhecida: use nenhuma, corrido, triplo ou cetim")),
        };
    }
    if let Some(c) = a.get("cor_preenchimento") {
        s.fill_color = color(c)?;
    }
    if let Some(c) = a.get("cor_linha") {
        s.line_color = color(c)?;
    }
    if let Some(c) = a.get("cor") {
        let c = color(c)?;
        if s.fill != FillKind::None && closed {
            s.fill_color = c;
        } else {
            s.line_color = c;
        }
    }
    let range = |key: &str, lo: f64, hi: f64| -> Result<Option<f64>, String> {
        match num(a, key)? {
            Some(v) if !(lo..=hi).contains(&v) => Err(format!("'{key}' deve ficar entre {lo} e {hi}")),
            v => Ok(v),
        }
    };
    if let Some(v) = range("densidade", 1.0, 10.0)? {
        s.fill_density = v;
    }
    if let Some(v) = range("densidade_cetim", 1.0, 10.0)? {
        s.satin_density = v;
    }
    if let Some(v) = range("largura_cetim", 0.5, 10.0)? {
        s.satin_width = v;
    }
    if let Some(v) = range("comprimento_ponto", 1.0, 10.0)? {
        s.fill_stitch_len = v;
    }
    if let Some(v) = range("passo_corrido", 0.5, 10.0)? {
        s.run_pitch = v;
    }
    if let Some(v) = range("compensacao", 0.0, 2.0)? {
        s.pull_comp = v;
    }
    if let Some(v) = boolean(a, "costura_base") {
        s.underlay = v;
    }
    if let Some(v) = boolean(a, "furo") {
        s.skip_under = v;
    }
    if let Some(v) = num(a, "angulo")? {
        s.fill_angle = v.rem_euclid(180.0);
    }
    if let Some(v) = string(a, "direcao") {
        s.dir_mode = match v.as_str() {
            "travada" => DirMode::Fixed,
            "automatica" => DirMode::Auto,
            "manual" => DirMode::Manual,
            o => return Err(format!("direção \"{o}\" desconhecida: use travada, automatica ou manual")),
        };
    } else if num(a, "angulo")?.is_some() && s.dir_mode == DirMode::Auto {
        s.dir_mode = DirMode::Fixed;
    }
    if let Some(list) = a.get("linhas_orientacao") {
        let list = list.as_array().ok_or("'linhas_orientacao' deve ser uma lista de [x1, y1, x2, y2]")?;
        if list.len() > MAX_GUIDES {
            return Err(format!("no máximo {MAX_GUIDES} linhas de orientação por objeto"));
        }
        let rings: Vec<Vec<P>> = sh.flat().into_iter().filter(|(v, c)| *c && v.len() >= 3).map(|(v, _)| v).collect();
        let mut ok: Vec<[P; 2]> = Vec::new();
        for (k, g) in list.iter().enumerate() {
            let v: Vec<f64> = g.as_array().map(|g| g.iter().filter_map(|x| x.as_f64()).collect()).unwrap_or_default();
            if v.len() != 4 {
                return Err(format!("a linha de orientação {} deve ser [x1, y1, x2, y2]", k + 1));
            }
            let (a0, b0) = (p(v[0], v[1]), p(v[2], v[3]));
            if !guided::guide_crosses(&rings, a0, b0) {
                notes.push(format!("Linha de orientação {} recusada: precisa começar e terminar fora do objeto, atravessando-o.", k + 1));
                continue;
            }
            if let Some(why) = guided::guide_conflict(&rings, &ok, a0, b0) {
                notes.push(format!("Linha de orientação {} recusada: {why}.", k + 1));
                continue;
            }
            ok.push([a0, b0]);
        }
        sh.guides = ok;
        if sh.guides.is_empty() {
            if sh.sew.dir_mode == DirMode::Manual {
                sh.sew.dir_mode = DirMode::Auto;
                notes.push("Sem linhas válidas: a direção ficou automática.".into());
            }
        } else {
            sh.sew.dir_mode = DirMode::Manual;
            sh.sew.fill_angle = guided::guide_angle(&sh.guides[0]);
            if sh.sew.fill == FillKind::None && closed {
                sh.sew.fill = FillKind::Tatami;
            }
        }
    } else if sh.sew.dir_mode == DirMode::Manual && sh.guides.is_empty() {
        notes.push("Direção manual sem linhas de orientação: informe 'linhas_orientacao'; até lá vale o ângulo travado.".into());
    }
    if sh.sew.fill == FillKind::None && sh.sew.line == LineKind::None {
        notes.push("Atenção: o objeto ficou sem preenchimento e sem linha, então não gera pontos.".into());
    }
    Ok(notes)
}

fn sew_json(s: &Sewing, closed: bool) -> Value {
    let mut o = Map::new();
    o.insert(
        "linha".into(),
        json!(match s.line {
            LineKind::None => "nenhuma",
            LineKind::Running => "corrido",
            LineKind::Triple => "triplo",
            LineKind::Satin => "cetim",
        }),
    );
    if s.line != LineKind::None {
        o.insert("cor_linha".into(), json!(s.line_color));
        if s.line == LineKind::Satin {
            o.insert("largura_cetim".into(), json!(s.satin_width));
        }
    }
    if closed {
        o.insert(
            "preenchimento".into(),
            json!(match s.fill {
                FillKind::None => "nenhum",
                FillKind::Tatami => "tatami",
                FillKind::Satin => "cetim",
            }),
        );
        if s.fill != FillKind::None {
            o.insert("cor_preenchimento".into(), json!(s.fill_color));
            o.insert("densidade".into(), json!(if s.fill == FillKind::Satin { s.satin_density } else { s.fill_density }));
            o.insert(
                "direcao".into(),
                json!(match s.dir_mode {
                    DirMode::Fixed => "travada",
                    DirMode::Auto => "automatica",
                    DirMode::Manual => "manual",
                }),
            );
            if s.dir_mode != DirMode::Auto {
                o.insert("angulo".into(), json!(round1(s.fill_angle)));
            }
        }
    }
    o.insert("costura_base".into(), json!(s.underlay));
    if s.skip_under {
        o.insert("furo".into(), json!(true));
    }
    Value::Object(o)
}

// ------------------------------------------------------------ small helpers

fn num(a: &Value, key: &str) -> Result<Option<f64>, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|x| x.is_finite()).map(Some).ok_or(format!("'{key}' deve ser um número")),
    }
}

fn string(a: &Value, key: &str) -> Option<String> {
    a.get(key).and_then(|v| v.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn boolean(a: &Value, key: &str) -> Option<bool> {
    a.get(key).and_then(|v| v.as_bool())
}

fn opt_bool(a: &Value, key: &str) -> Result<Option<bool>, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("'{key}' deve ser verdadeiro ou falso (true/false)")),
    }
}

fn opt_cut_jumps(a: &Value) -> Result<u32, String> {
    match a.get("saltos_corte") {
        None | Some(Value::Null) => Ok(formats::CUT_JUMPS_DEFAULT),
        Some(v) => {
            let n = v.as_u64().ok_or_else(|| {
                format!("'saltos_corte' deve ser um número inteiro entre {} e {}", formats::CUT_JUMPS_RANGE.0, formats::CUT_JUMPS_RANGE.1)
            })?;
            if !(formats::CUT_JUMPS_RANGE.0 as u64..=formats::CUT_JUMPS_RANGE.1 as u64).contains(&n) {
                return Err(format!("'saltos_corte' deve ficar entre {} e {}", formats::CUT_JUMPS_RANGE.0, formats::CUT_JUMPS_RANGE.1));
            }
            Ok(n as u32)
        }
    }
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn dedup(v: Vec<String>) -> Vec<String> {
    let mut o: Vec<String> = Vec::new();
    for s in v {
        if !o.contains(&s) {
            o.push(s);
        }
    }
    o
}

fn color_int(n: u64) -> Result<u8, String> {
    if (1..=64).contains(&n) {
        return Ok(n as u8);
    }
    if (threads::FIRST_CUSTOM as u64..=255).contains(&n) && threads::is_custom(n as u8) {
        return Ok(n as u8);
    }
    Err(format!(
        "cor {n} não encontrada (use um código da cartela em uso, 1 a 64 da cartela clássica, \"#rrggbb\" ou o nome da linha; veja listar_linhas e listar_cartelas)"
    ))
}

/// Match a colour against the slots already used in the design first (so
/// codes or names of used colours work even if another chart is active),
/// then fall back to `color()`.
fn match_used_color(used: &[u8], x: &Value) -> Result<u8, String> {
    if let Some(n) = x.as_u64() {
        if let Ok(u) = u8::try_from(n) {
            if used.contains(&u) {
                return Ok(u);
            }
        }
    }
    if let Some(s) = x.as_str().map(str::trim).filter(|s| !s.is_empty()) {
        let low = s.to_lowercase();
        if let Some(&c) = used.iter().find(|&&c| threads::code(c).to_lowercase() == low) {
            return Ok(c);
        }
        if let Some(&c) = used.iter().find(|&&c| threads::name(c).to_lowercase() == low) {
            return Ok(c);
        }
    }
    color(x)
}

/// A thread colour from a slot integer, a code of the current chart, "#rrggbb"
/// / "#rgb" (nearest in the current chart) or a thread name.
fn color(v: &Value) -> Result<u8, String> {
    if let Some(n) = v.as_u64() {
        return color_int(n);
    }
    let s = v
        .as_str()
        .ok_or("a cor deve ser um código da cartela em uso, um número (1-64), \"#rrggbb\" ou o nome de uma linha; veja listar_linhas e listar_cartelas")?
        .trim();
    if s.is_empty() {
        return Err("informe uma cor (código da cartela em uso, 1 a 64 da cartela clássica, \"#rrggbb\" ou nome da linha; veja listar_linhas e listar_cartelas)".into());
    }
    let cur = charts::current();
    let low = s.to_lowercase();
    if let Some(i) = cur.linhas.iter().position(|l| l.codigo.trim().to_lowercase() == low) {
        return charts::slot_for_entry(&cur, i);
    }
    if s.bytes().all(|b| b.is_ascii_digit()) {
        let n = s.parse::<u64>().map_err(|_| format!("cor \"{s}\" inválida; veja listar_linhas e listar_cartelas"))?;
        return color_int(n);
    }
    if let Some(hex) = s.strip_prefix('#') {
        let hex = if hex.len() == 3 { hex.chars().flat_map(|c| [c, c]).collect::<String>() } else { hex.to_string() };
        if hex.len() == 6 {
            if let Ok(v) = u32::from_str_radix(&hex, 16) {
                let rgb = [(v >> 16) as u8, (v >> 8) as u8, v as u8];
                let i = charts::nearest_in(&cur, rgb).ok_or_else(|| format!("a cartela \"{}\" está vazia; veja listar_cartelas", cur.nome))?;
                return charts::slot_for_entry(&cur, i);
            }
        }
        return Err(format!("cor \"{s}\" inválida: use #rrggbb ou #rgb"));
    }
    if let Some(i) = cur.linhas.iter().position(|l| l.nome.to_lowercase() == low) {
        return charts::slot_for_entry(&cur, i);
    }
    if let Some(i) = (1..=64u8).find(|&i| threads::PEC_THREADS[i as usize].name.to_lowercase() == low) {
        return Ok(i);
    }
    if let Some(i) = cur.linhas.iter().position(|l| l.nome.to_lowercase().contains(&low)) {
        return charts::slot_for_entry(&cur, i);
    }
    if let Some(i) = (1..=64u8).find(|&i| threads::PEC_THREADS[i as usize].name.to_lowercase().contains(&low)) {
        return Ok(i);
    }
    Err(format!("linha \"{s}\" não encontrada na cartela \"{}\" nem na cartela clássica; veja listar_linhas ou listar_cartelas", cur.nome))
}

/// A path through points: straight segments, or a smooth curve (Catmull-Rom).
fn through(v: &[P], closed: bool, smooth: bool) -> SubPath {
    let n = v.len();
    let nodes = (0..n)
        .map(|i| {
            if !smooth {
                return Node::corner(v[i]);
            }
            let prev = if i > 0 { v[i - 1] } else if closed { v[n - 1] } else { v[i] };
            let next = if i + 1 < n { v[i + 1] } else if closed { v[0] } else { v[i] };
            let t = (next - prev) * (1.0 / 6.0);
            Node { p: v[i], cin: v[i] - t, cout: v[i] + t }
        })
        .collect();
    SubPath { nodes, closed }
}

fn centroid(sp: &SubPath) -> P {
    let mut b = BBox::empty();
    for q in sp.flatten() {
        b.add(q);
    }
    b.center()
}

/// Shrink and centre imported items so they fit in the hoop (like the app's import).
fn fit_into(items: &mut [Item], hoop: Hoop) {
    let mut b = BBox::empty();
    for it in items.iter() {
        b.union(&it.bbox());
    }
    if !b.is_valid() {
        return;
    }
    let c = b.center();
    let s = ((hoop.w * 0.9) / b.w().max(0.1)).min((hoop.h * 0.9) / b.h().max(0.1)).min(1.0);
    let t = Affine { a: s, b: 0.0, c: 0.0, d: s, e: -c.x * s, f: -c.y * s };
    for it in items {
        it.transform(&t);
    }
}

fn resolve(path: &str) -> PathBuf {
    let path = path.trim();
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(h) = std::env::var_os("HOME") {
            return PathBuf::from(h).join(rest);
        }
    }
    let p = PathBuf::from(path);
    if p.is_absolute() {
        p
    } else {
        std::env::current_dir().map(|d| d.join(&p)).unwrap_or(p)
    }
}

fn out_path(a: &Value, ext: &str) -> Result<PathBuf, String> {
    out_path_key(a, "caminho", ext)
}

/// Where to write: adds the extension if missing; never overwrites unless
/// `sobrescrever` is true; the folder must exist.
fn out_path_key(a: &Value, key: &str, ext: &str) -> Result<PathBuf, String> {
    let raw = string(a, key).ok_or(format!("informe '{key}' (onde gravar o arquivo .{ext})"))?;
    let mut path = resolve(&raw);
    if path.extension().map_or(true, |e| e.to_string_lossy().to_lowercase() != ext) {
        path.set_extension(ext);
    }
    if path.exists() && !boolean(a, "sobrescrever").unwrap_or(false) {
        return Err(format!("{} já existe; para substituir, chame de novo com \"sobrescrever\": true", path.display()));
    }
    match path.parent() {
        Some(d) if !d.as_os_str().is_empty() && !d.is_dir() => Err(format!("a pasta {} não existe", d.display())),
        _ => Ok(path),
    }
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

// ------------------------------------------------------------ tool catalogue

fn schema(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required})
}

fn objetos() -> Value {
    json!({"description": "Números dos objetos (de listar_objetos, começando em 1), ou \"todos\".", "anyOf": [{"type": "array", "items": {"type": "integer", "minimum": 1}}, {"type": "string", "enum": ["todos"]}]})
}

fn sewing_props() -> Map<String, Value> {
    let v = json!({
        "preenchimento": {"type": "string", "enum": ["nenhum", "tatami", "cetim"], "description": "Preenchimento de formas fechadas. tatami: áreas grandes; cetim: faixas estreitas (até ~7 mm)."},
        "linha": {"type": "string", "enum": ["nenhuma", "corrido", "triplo", "cetim"], "description": "Costura do contorno ou da linha."},
        "cor": {"description": "Cor principal (preenchimento, ou a linha se não houver preenchimento): código da cartela em uso (ex.: \"OC012\"), número 1-64 (cartela clássica), \"#rrggbb\" ou nome."},
        "cor_preenchimento": {"description": "Código da cartela em uso, número 1-64 (cartela clássica), \"#rrggbb\" ou nome da linha."},
        "cor_linha": {"description": "Código da cartela em uso, número 1-64 (cartela clássica), \"#rrggbb\" ou nome da linha."},
        "densidade": {"type": "number", "description": "Linhas por mm do preenchimento tatami (padrão 4,5; 3-6 é o usual)."},
        "densidade_cetim": {"type": "number", "description": "Linhas por mm do cetim (padrão 4,5)."},
        "largura_cetim": {"type": "number", "description": "Largura da linha em cetim, mm (padrão 2; 0,5-10)."},
        "comprimento_ponto": {"type": "number", "description": "Comprimento do ponto do tatami, mm (padrão 4)."},
        "passo_corrido": {"type": "number", "description": "Comprimento do ponto corrido, mm (padrão 2)."},
        "direcao": {"type": "string", "enum": ["travada", "automatica", "manual"], "description": "travada: todos os pontos no 'angulo'; automatica: segue a forma (bom para faixas, letras, pétalas); manual: segue 'linhas_orientacao'."},
        "angulo": {"type": "number", "description": "Ângulo dos pontos em graus (0 = horizontal, 90 = vertical). Com direção travada."},
        "linhas_orientacao": {"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4}, "description": "Direção manual: linhas [x1, y1, x2, y2] em mm que atravessam o objeto de uma borda à outra (as duas pontas fora dele). Os pontos seguem cada linha e mudam suavemente entre elas. Não podem se cruzar dentro do objeto nem ficar quase em cima uma da outra."},
        "costura_base": {"type": "boolean", "description": "Costura de base por baixo (padrão true; deixa o bordado firme)."},
        "compensacao": {"type": "number", "description": "Compensação de puxada, mm (0-2)."},
        "furo": {"type": "boolean", "description": "Furo: na hora de costurar, o preenchimento deixa de fora a área coberta pelas peças costuradas depois (fica 1 mm por baixo delas). O contorno do objeto não muda; desligue para voltar ao normal."}
    });
    v.as_object().cloned().unwrap_or_default()
}

fn with_sewing(mut props: Map<String, Value>) -> Value {
    props.extend(sewing_props());
    Value::Object(props)
}

fn tool(name: &str, desc: &str, input: Value) -> Value {
    json!({"name": name, "description": desc, "inputSchema": input})
}

pub fn tools() -> Vec<Value> {
    let save = |what: &str| schema(json!({"caminho": {"type": "string", "description": format!("Arquivo {what} a gravar (caminho absoluto, ~/... ou relativo à pasta atual).")}, "sobrescrever": {"type": "boolean", "description": "Substituir se já existir (padrão false)."}}), &["caminho"]);
    let mut sh_props = Map::new();
    for (k, v) in [
        ("tipo", json!({"type": "string", "description": "retangulo, elipse, circulo, arco, leque, corda, poligono, estrela, linha, curva, ou o nome de uma forma da biblioteca (listar_formas), como coracao, flor-5, borboleta ou flores/tulipa. Formas da biblioteca: lado maior 40 mm se não der largura/altura; só uma das duas mantém a proporção; com várias peças, elas vêm agrupadas."})),
        ("raio_canto", json!({"type": "number", "description": "retangulo: raio dos cantos arredondados em mm (padrão 0)."})),
        ("angulo_inicial", json!({"type": "number", "description": "arco/leque/corda: ângulo onde começa, em graus (0 = direita, 90 = baixo; padrão 180)."})),
        ("angulo_final", json!({"type": "number", "description": "arco/leque/corda: ângulo onde termina (padrão 0). De 180 a 0 dá a metade de cima."})),
        ("x", json!({"type": "number", "description": "Centro x em mm (retangulo, elipse, estrela)."})),
        ("y", json!({"type": "number", "description": "Centro y em mm."})),
        ("largura", json!({"type": "number", "description": "Largura em mm."})),
        ("altura", json!({"type": "number", "description": "Altura em mm (padrão = largura)."})),
        ("rotacao", json!({"type": "number", "description": "Gira a forma, em graus (sentido horário na tela). Diferente de 'angulo', que é a direção dos pontos."})),
        ("pontos", json!({"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}, "description": "poligono, linha, curva: [[x, y], ...] em mm."})),
        ("suave", json!({"type": "boolean", "description": "Passa uma curva suave pelos pontos (padrão: true para curva)."})),
        ("fechado", json!({"type": "boolean", "description": "linha/curva: fecha o contorno (vira forma com preenchimento)."})),
        ("pontas", json!({"type": "integer", "description": "estrela: número de pontas (padrão 5)."})),
        ("raio_interno", json!({"type": "number", "description": "estrela: raio interno como fração do externo (padrão 0,45)."})),
        ("nome", json!({"type": "string"})),
    ] {
        sh_props.insert(k.into(), v);
    }
    let mut tx_props = Map::new();
    for (k, v) in [
        ("texto", json!({"type": "string", "description": "Texto (pode ter várias linhas)."})),
        ("tamanho_mm", json!({"type": "number", "description": "Altura das maiúsculas em mm (padrão 10; abaixo de 5 mm fica difícil de ler)."})),
        ("x", json!({"type": "number", "description": "Centro do texto, mm."})),
        ("y", json!({"type": "number"})),
        ("fonte", json!({"type": "string", "description": "Parte do nome do arquivo da fonte instalada (ex.: \"DejaVuSans-Bold\"). Padrão: uma fonte sem serifa em negrito."})),
        ("espacamento", json!({"type": "number", "description": "Espaço extra entre letras, mm."})),
    ] {
        tx_props.insert(k.into(), v);
    }
    let mut def_props = Map::new();
    def_props.insert("objetos".into(), objetos());
    let all_emb: Vec<&str> = formats::Format::ALL.iter().map(|f| f.label()).collect();
    let writable_exts: Vec<&str> = formats::Format::ALL.iter().copied().filter(|f| f.can_write()).map(|f| f.ext()).collect();
    let writable_labels: Vec<&str> = formats::Format::ALL.iter().copied().filter(|f| f.can_write()).map(|f| f.label()).collect();
    let machine_ids: Vec<&str> = MAQUINAS.iter().map(|m| m.id).collect();
    let fabric_ids: Vec<&str> = Tecido::ALL.iter().map(|t| t.id()).collect();
    vec![
        tool("ajuda", "Guia de uso e boas práticas de bordado para criar matrizes que bordam bem. Leia antes de começar um desenho.", schema(json!({}), &[])),
        tool(
            "novo_desenho",
            "Começa um desenho vazio. Coordenadas em mm com (0,0) no centro do bastidor; y cresce para baixo.",
            schema(json!({"largura_bastidor": {"type": "number", "description": "mm (padrão 130)"}, "altura_bastidor": {"type": "number", "description": "mm (padrão 180)"}, "nome": {"type": "string"}}), &[]),
        ),
        tool(
            "abrir",
            &format!("Abre um arquivo: bordado pronto ({}), vetor (.svg, .wmf, .emf), imagem (.png, .jpg, .bmp, .gif, .tiff, .webp — convertida em regiões de cor) ou projeto (.bordado).", all_emb.join(", ")),
            schema(
                json!({
                    "caminho": {"type": "string"},
                    "adicionar": {"type": "boolean", "description": "Acrescenta ao desenho atual em vez de substituir."},
                    "largura_mm": {"type": "number", "description": "Imagens: largura do resultado."},
                    "cores": {"type": "integer", "description": "Imagens: número de cores (1-12, padrão 6)."},
                    "cores_blocos": {"type": "array", "items": {"anyOf": [{"type": "integer"}, {"type": "string"}]}, "description": "DST/EXP (sem cores): cores dos blocos na ordem de costura (código da cartela em uso, 1-64 da clássica, \"#rrggbb\" ou nome)."},
                    "saltos_corte": {"type": "integer", "minimum": 1, "maximum": 10, "description": "DST: quantos saltos seguidos contam como corte de linha (1-10, padrão 3)."}
                }),
                &["caminho"],
            ),
        ),
        tool(
            "listar_formas",
            "Lista a biblioteca de formas prontas (desenhadas para o projeto) por categoria: básicas, estrelas, corações, setas, molduras, flores, folhas, animais, enfeites e as formas do usuário (SVGs na pasta indicada). Cada uma tem 'nome' para usar em adicionar_forma (tipo) e quantas peças tem.",
            schema(json!({"categoria": {"type": "string", "description": "Só esta categoria (ex.: flores)."}, "busca": {"type": "string", "description": "Parte do nome (sem precisar de acentos)."}}), &[]),
        ),
        tool("listar_objetos", "Lista os objetos na ordem de costura: número, nome, tipo, cores, centro, tamanho, costura e linhas de orientação.", schema(json!({}), &[])),
        tool(
            "adicionar_svg",
            "Desenha com SVG: cada caminho (path, circle, ellipse, rect, polygon...) vira um objeto. fill vira preenchimento tatami com direção automática, stroke vira linha (corrido abaixo de 1,5 mm de largura, cetim acima). Use width=\"80mm\" height=\"80mm\" viewBox=\"0 0 80 80\" para que 1 unidade = 1 mm; depois posicione com centro_x/centro_y. Cores viram as linhas mais próximas da cartela. Ordem dos elementos = ordem de costura (fundo primeiro).",
            schema(
                json!({"svg": {"type": "string", "description": "Documento SVG completo."}, "largura_mm": {"type": "number", "description": "Redimensiona o conjunto para esta largura."}, "centro_x": {"type": "number"}, "centro_y": {"type": "number"}, "nome": {"type": "string", "description": "Prefixo dos nomes."}, "agrupar": {"type": "boolean"}, "costura": {"type": "object", "description": "Costura aplicada a todos os objetos criados (mesmas chaves de definir_costura)."}}),
                &["svg"],
            ),
        ),
        tool("adicionar_forma", "Cria uma forma: retangulo (cantos arredondados com 'raio_canto'), elipse/circulo, arco (linha aberta), leque (fatia com o centro) ou corda (fechado em linha reta), estrela, poligono (pontos), linha ou curva (pontos). Formas fechadas: preenchimento tatami com direção automática e sem contorno; linhas: ponto corrido. 'rotacao' gira a forma. Aceita também as chaves de costura de definir_costura.", schema(with_sewing(sh_props), &["tipo"])),
        tool("adicionar_texto", "Escreve um texto com as fontes do computador; cada letra vira um objeto (agrupados), com cetim automático. Aceita as chaves de costura.", schema(with_sewing(tx_props), &["texto"])),
        tool("definir_costura", "Muda a costura de objetos: tipo de preenchimento e de linha, cores, densidade, direção (travada, automática ou manual com linhas de orientação), costura de base.", schema(with_sewing(def_props), &["objetos"])),
        tool(
            "definir_cor",
            "Troca a cor de objetos (também de bordados prontos).",
            schema(json!({"objetos": objetos(), "cor": {"description": "Código da cartela em uso (ex.: \"OC012\"), número 1-64 (cartela clássica), \"#rrggbb\" ou nome da linha."}, "alvo": {"type": "string", "enum": ["auto", "preenchimento", "linha", "ambos"]}}), &["objetos", "cor"]),
        ),
        tool(
            "listar_linhas",
            "A cartela de linhas em uso (ou a pedida): código, nome e cor de cada linha.",
            schema(json!({"cartela": {"type": "string", "description": "Nome ou id de outra cartela (veja listar_cartelas). Sem informar, mostra a cartela em uso."}}), &[]),
        ),
        tool(
            "listar_cartelas",
            "Lista todas as cartelas de linhas disponíveis (as do programa e as do usuário) e indica qual está em uso.",
            schema(json!({}), &[]),
        ),
        tool(
            "usar_cartela",
            "Escolhe a cartela de linhas em uso (nome ou id de listar_cartelas). Com converter=true, troca as cores já usadas no desenho pelas mais próximas da nova cartela.",
            schema(
                json!({
                    "cartela": {"type": "string", "description": "Nome ou id da cartela (veja listar_cartelas)."},
                    "converter": {"type": "boolean", "description": "Se true, troca todas as cores já usadas no desenho pelas mais próximas da nova cartela (padrão false)."}
                }),
                &["cartela"],
            ),
        ),
        tool(
            "definir_tecido",
            "Define o tipo de tecido do desenho (ajusta densidade, costura de base e compensação de puxada ao gerar pontos). Sem 'tecido', lista os tipos disponíveis e o atual.",
            schema(json!({"tecido": {"type": "string", "enum": &fabric_ids, "description": "Tipo de tecido: fino, medio (padrão), grosso, malha ou toalha."}}), &[]),
        ),
        tool(
            "definir_maquina",
            "Define o tipo de máquina de bordar (limita os bastidores sugeridos e avisa quando o bastidor passa do limite). Sem 'maquina', lista os tipos e o atual.",
            schema(json!({"maquina": {"type": "string", "enum": &machine_ids, "description": "Id do tipo de máquina (sem informar, lista as opções)."}}), &[]),
        ),
        tool("mover_objetos", "Move objetos: por dx/dy, ou levando o centro do conjunto para centro_x/centro_y.", schema(json!({"objetos": objetos(), "dx": {"type": "number"}, "dy": {"type": "number"}, "centro_x": {"type": "number"}, "centro_y": {"type": "number"}}), &["objetos"])),
        tool("girar_objetos", "Gira objetos (graus, sentido horário na tela) em torno do centro do conjunto ou de centro_x/centro_y.", schema(json!({"objetos": objetos(), "graus": {"type": "number"}, "centro_x": {"type": "number"}, "centro_y": {"type": "number"}}), &["objetos", "graus"])),
        tool("redimensionar_objetos", "Redimensiona objetos por 'escala' ou para 'largura'/'altura' em mm.", schema(json!({"objetos": objetos(), "escala": {"type": "number"}, "largura": {"type": "number"}, "altura": {"type": "number"}, "manter_proporcao": {"type": "boolean", "description": "padrão true"}}), &["objetos"])),
        tool("espelhar_objetos", "Espelha objetos: horizontal troca esquerda e direita; vertical troca cima e baixo.", schema(json!({"objetos": objetos(), "eixo": {"type": "string", "enum": ["horizontal", "vertical"]}}), &["objetos"])),
        tool("excluir_objetos", "Exclui objetos (os números dos seguintes mudam).", schema(json!({"objetos": objetos()}), &["objetos"])),
        tool("agrupar", "Agrupa objetos (movem juntos no editor).", schema(json!({"objetos": objetos()}), &["objetos"])),
        tool("desagrupar", "Desfaz o grupo dos objetos.", schema(json!({"objetos": objetos()}), &["objetos"])),
        tool(
            "ordem_de_costura",
            "Muda a ordem de costura: leva 'objeto' (ou vários em 'objetos', juntos na ordem relativa) para 'posicao' (\"primeiro\", \"ultimo\" ou número a partir de 1 = lugar do primeiro), ou aplica 'ordem' com todos os números na nova ordem. Quem é costurado depois fica por cima.",
            schema(
                json!({
                    "objeto": {"type": "integer"},
                    "objetos": objetos(),
                    "posicao": {"description": "\"primeiro\", \"ultimo\" ou número (posição do primeiro, a partir de 1)"},
                    "ordem": {"type": "array", "items": {"type": "integer"}}
                }),
                &[],
            ),
        ),
        tool(
            "otimizar_ordem",
            "Junta objetos da mesma cor para ter menos trocas de linha, mantendo a ordem dentro de cada cor. Com 'cores', segue a sequência informada (as demais vêm depois). Avisa se objetos sobrepostos mudaram de frente para trás; confira na prévia.",
            schema(
                json!({"cores": {"type": "array", "items": {"anyOf": [{"type": "integer"}, {"type": "string"}]}, "description": "Ordem opcional das cores (código da cartela, 1-64, \"#rrggbb\" ou nome)."}}),
                &[],
            ),
        ),
        tool("alinhar", "Alinha objetos entre si.", schema(json!({"objetos": objetos(), "modo": {"type": "string", "enum": ["esquerda", "direita", "topo", "base", "centro_horizontal", "centro_vertical"]}}), &["objetos", "modo"])),
        tool("centralizar", "Leva objetos (padrão: todos) para o centro do bastidor.", schema(json!({"objetos": objetos()}), &[])),
        tool(
            "medir",
            "Mede sem mudar nada: com 'de' e 'ate', a distância e o ângulo entre dois pontos; com 1 objeto, seu tamanho, centro e bordas; com 2 objetos, a distância entre os centros e o espaço (ou a sobreposição) entre as bordas. Tudo em mm.",
            schema(
                json!({"de": {"type": "array", "description": "[x, y] em mm"}, "ate": {"type": "array", "description": "[x, y] em mm"}, "objetos": {"type": "array", "items": {"type": "integer"}, "description": "1 ou 2 números de listar_objetos."}}),
                &[],
            ),
        ),
        tool(
            "linhas_guia",
            "Linhas-guia do desenho (as que a pessoa puxa da régua; objetos arrastados encostam nelas). Ficam salvas no projeto e não são bordadas. 'acao': listar (padrão), adicionar, remover ou limpar. Posições em mm a partir do centro do bastidor.",
            schema(
                json!({
                    "acao": {"type": "string", "enum": ["listar", "adicionar", "remover", "limpar"]},
                    "verticais": {"description": "Posições x das linhas verticais: um número ou uma lista.", "anyOf": [{"type": "number"}, {"type": "array", "items": {"type": "number"}}]},
                    "horizontais": {"description": "Posições y das linhas horizontais: um número ou uma lista.", "anyOf": [{"type": "number"}, {"type": "array", "items": {"type": "number"}}]}
                }),
                &[],
            ),
        ),
        tool(
            "cortar_com_faca",
            "Faca: corta objetos em pedaços ao longo de uma linha que os atravessa de um lado ao outro (comece e termine fora do objeto). Cada pedaço vira um objeto com a mesma costura, no lugar do original na ordem de costura. Linhas abertas também são cortadas onde a faca passa. Sem 'objetos', corta tudo o que a linha atravessar.",
            schema(json!({"linha": {"type": "array", "description": "[x1, y1, x2, y2] em mm, ou uma lista de pontos [[x, y], ...] para um corte em zigue-zague."}, "objetos": objetos()}), &["linha"]),
        ),
        tool(
            "recortar_sobreposicao",
            "Recorta de cada objeto em 'objetos' a área coberta pelas peças costuradas DEPOIS dele (as que ficam por cima), deixando 'sobreposicao' mm por baixo delas para não aparecer o tecido. Assim a peça de baixo não é bordada embaixo da de cima (menos pontos, bordado mais macio). 'por' limita quais peças recortam (padrão: todas as costuradas depois). Os números dos objetos não mudam; furos e pedaços separados ficam no mesmo objeto.",
            schema(json!({"objetos": objetos(), "por": objetos(), "sobreposicao": {"type": "number", "description": "mm deixados por baixo das peças de cima (0 a 5; padrão 1)."}}), &["objetos"]),
        ),
        tool(
            "travar_objetos",
            "Trava objetos (travar=true, padrão) ou destrava (travar=false). Travados não podem ser escolhidos nem movidos na janela, e \"todos\" nas outras ferramentas os deixa de fora. Com travar=false, \"todos\" destrava todos.",
            schema(json!({"objetos": objetos(), "travar": {"type": "boolean"}}), &["objetos"]),
        ),
        tool(
            "editar_forma",
            "Muda as medidas de retângulos e arcos depois de criados: 'raio_canto' (retângulo; 0 = cantos retos, limitado à metade do lado menor), 'angulo_inicial'/'angulo_final' em graus (0 = direita, 90 = baixo) e 'tipo_arco' (arco aberto, leque com o centro ou corda fechada). A posição, o tamanho e a rotação ficam; a costura também. Só vale para formas cujos pontos não foram mudados à mão (listar_objetos mostra 'medidas' quando é possível).",
            schema(
                json!({"objetos": objetos(), "raio_canto": {"type": "number", "description": "mm"}, "angulo_inicial": {"type": "number"}, "angulo_final": {"type": "number"}, "tipo_arco": {"type": "string", "enum": ["arco", "leque", "corda"]}}),
                &["objetos"],
            ),
        ),
        tool(
            "unir",
            "Une formas fechadas numa só, com o contorno de fora (onde se sobrepõem vira uma área só, sem costura dobrada). O resultado fica no lugar e com a costura do primeiro na ordem; os outros somem (os números mudam).",
            schema(json!({"objetos": objetos()}), &["objetos"]),
        ),
        tool("intersecao", "Deixa só a área que todas as formas fechadas informadas cobrem, no lugar do primeiro na ordem; os outros somem.", schema(json!({"objetos": objetos()}), &["objetos"])),
        tool("regiao_para_linha", "A área preenchida vira só o contorno costurado (ponto corrido na cor do preenchimento, se não havia contorno).", schema(json!({"objetos": objetos()}), &["objetos"])),
        tool(
            "linhas_paralelas",
            "Cria contornos paralelos a uma forma fechada, por fora ou por dentro, cada um como linha de ponto corrido costurada logo depois da forma (bom para molduras e ecos).",
            schema(json!({"objetos": objetos(), "distancia": {"type": "number", "description": "mm entre o contorno e a 1ª linha e entre as linhas (0,2-100; padrão 2)"}, "quantidade": {"type": "integer", "description": "1-20 (padrão 1)"}, "lado": {"type": "string", "enum": ["fora", "dentro"]}}), &["objetos"]),
        ),
        tool(
            "dividir_no_ponto",
            "Divide o contorno de um objeto num dos seus pontos: um contorno fechado se abre ali (vira linha); uma linha aberta vira duas.",
            schema(json!({"objeto": {"type": "integer"}, "linha": {"type": "integer", "description": "Qual linha do objeto (1 = primeira, padrão)."}, "ponto": {"type": "integer", "description": "Número do ponto nessa linha, a partir de 1."}}), &["objeto", "ponto"]),
        ),
        tool(
            "copiar_espelhado",
            "Faz uma cópia espelhada dos objetos, encostada ao lado escolhido com 'espaco' mm entre eles (bom para desenhos simétricos).",
            schema(json!({"objetos": objetos(), "lado": {"type": "string", "enum": ["direita", "esquerda", "abaixo", "acima"]}, "espaco": {"type": "number", "description": "mm (padrão 2; negativo sobrepõe)"}}), &["objetos"]),
        ),
        tool(
            "copiar_em_linha",
            "Faz cópias em fila: 'quantidade' cópias, 'espaco' mm entre elas, na direção 'angulo' (0 = direita, 90 = para baixo).",
            schema(json!({"objetos": objetos(), "quantidade": {"type": "integer", "description": "1-100 (padrão 3)"}, "espaco": {"type": "number", "description": "mm (padrão 2)"}, "angulo": {"type": "number", "description": "graus (padrão 0)"}}), &["objetos"]),
        ),
        tool(
            "copiar_em_grade",
            "Faz cópias em linhas e colunas (o original é a primeira casa da grade).",
            schema(json!({"objetos": objetos(), "linhas": {"type": "integer", "description": "1-50 (padrão 2)"}, "colunas": {"type": "integer", "description": "1-50 (padrão 2)"}, "espaco": {"type": "number", "description": "mm entre colunas (padrão 2)"}, "espaco_vertical": {"type": "number", "description": "mm entre linhas (padrão = espaco)"}}), &["objetos"]),
        ),
        tool(
            "copiar_em_circulo",
            "Distribui cópias em volta de um círculo (ou elipse com raio_x ≠ raio_y). O original fica no alto e o centro fica 'raio' mm abaixo dele. 'quantidade' conta o original.",
            schema(json!({"objetos": objetos(), "quantidade": {"type": "integer", "description": "2-100 (padrão 6)"}, "raio": {"type": "number", "description": "mm (padrão 30)"}, "raio_x": {"type": "number"}, "raio_y": {"type": "number"}, "girar": {"type": "boolean", "description": "Cada cópia acompanha a curva (padrão true)."}}), &["objetos"]),
        ),
        tool(
            "padrao_floral",
            "Transforma uma pétala numa flor: cópias giradas em volta de um centro logo abaixo da pétala ('distancia' mm abaixo da ponta de baixo) e, com unir=true (padrão), tudo vira uma forma só.",
            schema(json!({"objetos": objetos(), "petalas": {"type": "integer", "description": "2-48 (padrão 6)"}, "distancia": {"type": "number", "description": "mm (padrão 0)"}, "unir": {"type": "boolean"}}), &["objetos"]),
        ),
        tool("desfazer", "Desfaz a última alteração.", schema(json!({}), &[])),
        tool(
            "conexao",
            "Diz se o agente está ligado à janela aberta do OpenStitch (as mudanças aparecem ao vivo na tela da pessoa) ou trabalhando num desenho separado, sem janela.",
            schema(json!({}), &[]),
        ),
        tool("estatisticas", "Pontos, cores na ordem (com código da cartela e cartela), trocas de linha, cortes (e a regra atual), tamanho, se cabe no bastidor, tecido, máquina e tempo estimado.", schema(json!({}), &[])),
        tool(
            "cortes_de_linha",
            "Consulta ou muda a regra de cortes de linha do desenho (salva no projeto e usada ao exportar PES). Sem parâmetros, informa a regra atual e quantos cortes o desenho tem. Nos saltos sem corte, a máquina deixa a linha passar por cima do tecido para ser cortada à mão depois; cada corte automático toma tempo da máquina.",
            schema(
                json!({
                    "quando": {"type": "string", "enum": ["sempre", "entre_objetos", "nunca"], "description": "\"sempre\": corta em todo salto acima do mínimo; \"entre_objetos\": corta só ao mudar de objeto; \"nunca\": não corta nos saltos."},
                    "minimo_mm": {"type": "number", "description": "Comprimento mínimo do salto para cortar, em mm (2 a 50; padrão 2)."}
                }),
                &[],
            ),
        ),
        tool(
            "previa",
            "Imagem PNG do bordado com o visual de linha real (ou linhas finas). Pode ajustar espessura da linha, brilho e direção da luz, marcar cortes (tesouras) e saltos (linhas vermelhas), e sobrepor uma imagem de fundo para comparação (sem alterar o desenho).",
            schema(
                json!({
                    "largura_px": {"type": "integer", "description": "200-2000 (padrão 800)"},
                    "realista": {"type": "boolean", "description": "padrão true"},
                    "area": {"type": "string", "enum": ["desenho", "bastidor"]},
                    "espessura_linha_mm": {"type": "number", "description": "Espessura da linha no visual realista, mm (0,1-1,0; padrão 0,4)."},
                    "brilho": {"type": "number", "description": "Brilho da linha no visual realista, em % (0-200; padrão 100)."},
                    "luz_graus": {"type": "number", "description": "De onde vem a luz, em graus no sentido horário a partir do topo (0 = topo, 90 = direita, padrão 315 = cima-esquerda)."},
                    "cortes": {"type": "boolean", "description": "Marca onde a linha é cortada com um ícone de tesoura (padrão false)."},
                    "saltos": {"type": "boolean", "description": "Mostra os saltos do bastidor como linhas vermelhas finas (padrão false)."},
                    "imagem_fundo": {
                        "type": "object",
                        "description": "Imagem de referência (PNG/JPG) só nesta prévia, para comparar com o bordado (não altera o desenho).",
                        "properties": {
                            "caminho": {"type": "string", "description": "Caminho do arquivo de imagem (obrigatório)."},
                            "largura_mm": {"type": "number", "description": "Largura em mm (padrão: 90% do bastidor, limitado também pela altura)."},
                            "centro_x": {"type": "number", "description": "Centro x em mm (padrão 0)."},
                            "centro_y": {"type": "number", "description": "Centro y em mm (padrão 0)."},
                            "opacidade": {"type": "number", "description": "Opacidade de 0,05 a 1 (padrão 0,5)."},
                            "por_cima": {"type": "boolean", "description": "Desenha por cima dos pontos em vez de por baixo (padrão false)."}
                        },
                        "required": ["caminho"]
                    },
                    "salvar_em": {"type": "string", "description": "Também grava o PNG neste arquivo."},
                    "sobrescrever": {"type": "boolean"}
                }),
                &[],
            ),
        ),
        tool("salvar_projeto", "Grava o projeto (.bordado) para continuar editando no OpenStitch.", save(".bordado")),
        tool(
            "exportar_bordado",
            &format!("Grava o bordado para a máquina em {} (formato por 'formato' ou pela extensão de 'caminho'; padrão PES). Nunca substitui um arquivo existente sem sobrescrever=true.", writable_labels.join(", ")),
            schema(
                json!({
                    "caminho": {"type": "string", "description": "Arquivo de bordado a gravar (caminho absoluto, ~/... ou relativo à pasta atual)."},
                    "formato": {"type": "string", "enum": &writable_exts, "description": "Formato de saída (quando omitido, vem da extensão de 'caminho' ou PES)."},
                    "sobrescrever": {"type": "boolean", "description": "Substituir se já existir (padrão false)."},
                    "marcar_cortes": {"type": "boolean", "description": "DST: marca os cortes de linha com saltos seguidos (padrão true)."},
                    "saltos_corte": {"type": "integer", "minimum": 1, "maximum": 10, "description": "DST: quantos saltos seguidos marcam um corte (1-10, padrão 3)."}
                }),
                &["caminho"],
            ),
        ),
        tool("exportar_pes", "Grava o bordado em PES para a máquina de bordar. Nunca substitui um arquivo existente sem sobrescrever=true.", save(".pes")),
        tool(
            "converter_pasta",
            &format!("Converte todos os arquivos de bordado de uma pasta (sem subpastas) para {} na subpasta convertidos-<ext>, sem substituir arquivos existentes.", writable_labels.join(", ")),
            schema(
                json!({
                    "pasta": {"type": "string", "description": "Pasta onde estão os arquivos de bordado (caminho absoluto, ~/... ou relativo à pasta atual)."},
                    "formato": {"type": "string", "enum": &writable_exts, "description": "Formato de saída."},
                    "marcar_cortes": {"type": "boolean", "description": "DST: marca os cortes de linha com saltos seguidos (padrão true)."},
                    "saltos_corte": {"type": "integer", "minimum": 1, "maximum": 10, "description": "DST: quantos saltos seguidos contam como corte de linha (1-10, padrão 3)."}
                }),
                &["pasta", "formato"],
            ),
        ),
    ]
}

const LIVE_ON: &str = "Conectado à janela aberta do OpenStitch: cada mudança aparece na tela da pessoa e pode ser desfeita com Ctrl+Z.";
const LIVE_OFF: &str = "A janela do OpenStitch não está aberta, ou não permite o agente (Arquivo → Permitir agente de IA): trabalhando num desenho separado, sem janela. Grave com exportar_bordado, exportar_pes ou salvar_projeto.";

const INSTRUCTIONS: &str = "OpenStitch cria matrizes de bordado. Comece com 'ajuda' (boas práticas) e 'conexao' (se a janela do app está aberta, o trabalho aparece ao vivo nela e o desenho dela é o que você edita; então não chame novo_desenho sem a pessoa pedir, para não apagar o que ela fez). Sem janela, comece com 'novo_desenho'. Desenhe com adicionar_svg (o mais expressivo), adicionar_forma e adicionar_texto; ajuste com definir_costura, definir_cor (cartela padrão OpenColours, códigos como \"OC012\", 1-64 clássicos ou \"#rrggbb\"; veja listar_cartelas, usar_cartela e listar_linhas), definir_tecido e definir_maquina; confira com previa e estatisticas; grave com exportar_bordado (PES, PEC, DST, EXP, JEF, HUS, SHV, PCS, SEW ou XXX) ou exportar_pes, ou converta uma pasta com converter_pasta. Medidas em mm, (0,0) no centro do bastidor, y para baixo.";

const GUIDE: &str = "\
GUIA DO OPENSTITCH PARA AGENTES

Coordenadas
- Tudo em milímetros. (0, 0) é o centro do bastidor; x cresce para a direita e y para BAIXO.
- Bastidor padrão: 130 × 180 mm (x de -65 a 65, y de -90 a 90). Deixe ~5 mm de folga das bordas.
- A pessoa pode ver polegadas na janela, mas as ferramentas usam sempre mm. medir dá distâncias e espaços entre objetos; linhas_guia mostra as guias que a pessoa marcou (alinhe as peças a elas quando fizer sentido).

Como montar um desenho
1. novo_desenho (escolha o bastidor).
2. Desenhe do fundo para a frente: o que é costurado depois fica por cima. Ex.: folhas e caule, depois pétalas de trás, pétalas da frente, miolo, detalhes.
3. adicionar_svg é a forma mais rica: escreva um SVG com width=\"Wmm\" height=\"Hmm\" viewBox=\"0 0 W H\" (1 unidade = 1 mm) e posicione com centro_x/centro_y. Cada <path>/<ellipse>/<circle> com fill vira um objeto preenchido; stroke vira linha.
4. Ajuste costura e cores com definir_costura / definir_cor; veja o resultado com previa; corrija; exporte com exportar_pes.

Boas práticas de bordado
- Tamanho mínimo: detalhes preenchidos com menos de ~2 mm de largura não bordam bem; use linha em cetim (1-4 mm) ou ponto corrido para traços finos.
- Cetim (preenchimento \"cetim\" ou linha \"cetim\") é para faixas de até ~7 mm de largura: bordas, caules, letras, pétalas estreitas. Acima disso use tatami.
- Tatami: densidade 4-5 linhas/mm; comprimento do ponto 3-4 mm. Para áreas muito grandes, 3,5-4 deixa o bordado mais macio.
- Direção: \"automatica\" faz os pontos seguirem a forma (ótimo para pétalas, folhas, faixas curvas, letras). \"manual\" com linhas_orientacao dá controle total (ex.: nervuras de folha: linhas atravessando a folha de borda a borda, inclinadas como as nervuras). Formas vizinhas com direções diferentes ficam mais bonitas e realçam o relevo.
- Sobreposição: deixe peças vizinhas se sobreporem ~1 mm (a de cima cobre a de baixo) para não aparecer o tecido entre elas.
- Cores e cartelas: a cartela padrão é a OpenColours (códigos como \"OC012\"). Use listar_cartelas para ver as cartelas (inclusive as do usuário em CSV), usar_cartela para trocar (com converter=true converte as cores do desenho) e listar_linhas para listar as linhas. Em 'cor', use código da cartela em uso, 1-64 (cartela clássica), \"#rrggbb\" (linha mais próxima da cartela em uso) ou nome. Cada troca de cor custa tempo: use poucas cores (até ~8-10); otimizar_ordem agrupa por cor (aceita 'cores' para escolher a sequência e mantém a ordem dentro de cada cor), e ordem_de_costura move um ou vários objetos juntos. Degradês: use 2-4 tons da cartela em peças sobrepostas.
- Tecido e máquina: definir_tecido (fino, medio, grosso, malha, toalha) ajusta densidade, costura de base e compensação de puxada ao gerar pontos; definir_maquina define o tipo de máquina e avisa quando o bastidor passa do limite dela.
- Cortes de linha: cortes_de_linha ajusta quando a máquina corta nos saltos (\"sempre\", \"entre_objetos\" ou \"nunca\") e o salto mínimo (2-50 mm).
- Contorno: um contorno em ponto corrido ou cetim estreito (1-1,5 mm) numa cor escura define bem as formas.
- Costura de base: deixe ligada em preenchimentos (estabiliza o tecido).
- Texto: maiúsculas com pelo menos 5-6 mm de altura.
- Confira sempre com previa (veja se há buracos, peças fora do lugar, cores erradas; use cortes/saltos para checar os cortes de linha e imagem_fundo para comparar com uma referência) e com estatisticas (cabe no bastidor? quantos pontos? Até ~30-40 mil pontos é um bordado médio).

Arquivos
- exportar_bordado grava para a máquina em PES, PEC, DST, EXP, JEF, HUS, SHV, PCS, SEW ou XXX (VIP e PHC só abrem) (exportar_pes continua valendo para PES); abrir também lê esses formatos, mais PHC (somente leitura), SVG, WMF, EMF e imagens (PNG, JPG, BMP, GIF, TIFF, WEBP). Em DST/EXP, que não guardam cores, use cores_blocos ou definir_cor. converter_pasta converte todos os bordados de uma pasta de uma vez, sem sobrescrever. salvar_projeto grava o projeto editável (.bordado) que abre no OpenStitch.
- Nenhum arquivo existente é substituído sem \"sobrescrever\": true.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pes;

    fn call(srv: &mut Server, id: u64, name: &str, args: Value) -> Value {
        let r = srv.handle(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}})).expect("answer");
        assert!(r.get("error").is_none(), "{name}: {r}");
        r["result"].clone()
    }

    fn ok(srv: &mut Server, id: u64, name: &str, args: Value) -> String {
        let r = call(srv, id, name, args);
        assert_eq!(r["isError"], false, "{name}: {r}");
        r["content"].as_array().unwrap().iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n")
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("openstitch-mcp-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join(name)
    }

    struct CustomGuard(std::sync::MutexGuard<'static, ()>);

    impl CustomGuard {
        fn lock() -> Self {
            let g = threads::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            threads::set_custom(Default::default());
            let _ = charts::set_current(charts::DEFAULT_ID);
            CustomGuard(g)
        }
    }

    impl Drop for CustomGuard {
        fn drop(&mut self) {
            threads::set_custom(Default::default());
            let _ = charts::set_current(charts::DEFAULT_ID);
        }
    }

    /// A whole MCP conversation: handshake, tool list, drawing, export, read back.
    #[test]
    fn mcp_conversation_creates_and_exports() {
        let _guard = CustomGuard::lock();
        let mut srv = Server::default();
        let init = srv.handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "teste", "version": "1"}}})).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "openstitch");
        assert!(init["result"]["capabilities"]["tools"].is_object());
        assert!(srv.handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
        let list = srv.handle(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).unwrap();
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        for n in ["novo_desenho", "adicionar_svg", "adicionar_forma", "definir_costura", "previa", "exportar_pes"] {
            assert!(names.contains(&n), "missing {n}");
        }
        for t in list["result"]["tools"].as_array().unwrap() {
            assert_eq!(t["inputSchema"]["type"], "object", "{}", t["name"]);
        }
        ok(&mut srv, 3, "novo_desenho", json!({"largura_bastidor": 100, "altura_bastidor": 100}));
        ok(&mut srv, 4, "adicionar_forma", json!({"tipo": "circulo", "largura": 30, "cor": "#ff0000"}));
        ok(&mut srv, 5, "adicionar_forma", json!({"tipo": "linha", "pontos": [[-30, 25], [30, 25]], "linha": "cetim", "largura_cetim": 2, "cor": 20}));
        let listed = ok(&mut srv, 6, "listar_objetos", json!({}));
        assert!(listed.contains("\"numero\": 2"));
        // errors come back as tool errors the agent can read
        let bad = call(&mut srv, 7, "mover_objetos", json!({"objetos": [9], "dx": 1}));
        assert_eq!(bad["isError"], true);
        // unknown tool and method
        let r = srv.handle(&json!({"jsonrpc": "2.0", "id": 8, "method": "tools/call", "params": {"name": "nada", "arguments": {}}})).unwrap();
        assert!(r["error"].is_object());
        let r = srv.handle(&json!({"jsonrpc": "2.0", "id": 9, "method": "outra/coisa"})).unwrap();
        assert_eq!(r["error"]["code"], -32601);
        // preview is a PNG image
        let pv = call(&mut srv, 10, "previa", json!({"largura_px": 300}));
        assert_eq!(pv["content"][0]["type"], "image");
        assert!(pv["content"][0]["data"].as_str().unwrap().starts_with("iVBORw0KGgo"));
        // export, refuse overwrite, read back
        let f = tmp("teste.pes");
        let _ = std::fs::remove_file(&f);
        ok(&mut srv, 11, "exportar_pes", json!({"caminho": f.to_string_lossy()}));
        let again = call(&mut srv, 12, "exportar_pes", json!({"caminho": f.to_string_lossy()}));
        assert_eq!(again["isError"], true, "must not overwrite");
        let back = pes::read_pes(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!(back.runs.len(), 2);
        ok(&mut srv, 13, "desfazer", json!({}));
        assert_eq!(srv.items.len(), 1);
    }

    /// Etapa 11: guide lines are kept with the project; measuring changes nothing.
    #[test]
    fn guides_and_measures() {
        let _guard = CustomGuard::lock();
        let mut srv = Server::default();
        let msg = ok(&mut srv, 1, "linhas_guia", json!({"acao": "adicionar", "verticais": [20, -20], "horizontais": 10}));
        assert!(msg.contains("x = -20, 20") && msg.contains("y = 10"), "{msg}");
        assert!(srv.call("linhas_guia", &json!({"acao": "adicionar", "verticais": 5000})).is_err());
        ok(&mut srv, 2, "linhas_guia", json!({"acao": "remover", "verticais": 20.3}));
        assert_eq!(srv.guides.x, vec![-20.0]);
        assert!(srv.call("linhas_guia", &json!({"acao": "remover", "horizontais": 40})).is_err());
        // saved and opened again with the project
        ok(&mut srv, 3, "adicionar_forma", json!({"tipo": "quadrado", "largura": 10, "x": -20}));
        ok(&mut srv, 4, "adicionar_forma", json!({"tipo": "quadrado", "largura": 10, "x": 20}));
        assert!(ok(&mut srv, 5, "listar_objetos", json!({})).contains("Linhas-guia"));
        let f = tmp("guias.bordado");
        let _ = std::fs::remove_file(&f);
        ok(&mut srv, 6, "salvar_projeto", json!({"caminho": f.to_string_lossy()}));
        let mut other = Server::default();
        ok(&mut other, 7, "abrir", json!({"caminho": f.to_string_lossy()}));
        assert_eq!(other.guides, srv.guides);
        ok(&mut other, 8, "novo_desenho", json!({}));
        assert!(other.guides.is_empty());
        // a project saved before guides existed still opens
        let old: Project = serde_json::from_str(r#"{"format": "bordado-1", "hoop": {"w": 100, "h": 100}, "items": []}"#).unwrap();
        assert!(old.guias.is_empty());
        // measures
        let m = ok(&mut srv, 9, "medir", json!({"de": [0, 0], "ate": [30, 40]}));
        assert!(m.contains("50.0 mm") && m.contains("53.1°"), "{m}");
        let m = ok(&mut srv, 10, "medir", json!({"objetos": [1, 2]}));
        assert!(m.contains("40.0 mm") && m.contains("30.0 mm de espaço na horizontal") && m.contains("sobrepostos 10.0 mm na vertical"), "{m}");
        assert!(ok(&mut srv, 11, "medir", json!({"objetos": [1]})).contains("10.0 × 10.0 mm"));
        assert!(srv.call("medir", &json!({"de": [0, 0]})).is_err());
        ok(&mut srv, 12, "linhas_guia", json!({"acao": "limpar"}));
        assert!(srv.guides.is_empty());
    }

    /// Etapa 10: shapes from the library.
    #[test]
    fn library_shapes_by_name() {
        let _guard = CustomGuard::lock();
        let mut srv = Server::default();
        let list = ok(&mut srv, 1, "listar_formas", json!({"categoria": "Corações"}));
        assert!(list.contains("coracao-vazado") && !list.contains("borboleta"), "{list}");
        assert!(ok(&mut srv, 2, "listar_formas", json!({"busca": "TULIPA"})).contains("\"total\": 1"));
        assert!(srv.call("listar_formas", &json!({"categoria": "naves"})).is_err());
        // one piece, width given: proportion kept, colour applied
        ok(&mut srv, 3, "adicionar_forma", json!({"tipo": "Coração", "largura": 30, "x": -20, "cor": "#0000ff"}));
        let b = srv.items[0].bbox();
        assert!((b.w() - 30.0).abs() < 0.2 && b.h() < 30.0 && (b.center().x + 20.0).abs() < 0.1);
        let Body::Shape(s) = &srv.items[0].body else { panic!() };
        let cur = charts::current();
        let want = charts::slot_for_entry(&cur, charts::nearest_in(&cur, [0, 0, 255]).unwrap()).unwrap();
        assert_eq!(s.sew.fill_color, want);
        assert_eq!(srv.items[0].name, "Coração");
        // several pieces come grouped, default size 40 mm
        let msg = ok(&mut srv, 4, "adicionar_forma", json!({"tipo": "flores/tulipa", "x": 30, "nome": "Tulipa do canto"}));
        assert!(msg.contains("agrupadas"), "{msg}");
        assert_eq!(srv.items.len(), 4);
        assert!(srv.items[1..].iter().all(|i| i.group.is_some() && i.group == srv.items[1].group));
        assert_eq!(srv.items[3].name, "Tulipa do canto 3");
        let b = srv.bbox_of(&[1, 2, 3]);
        assert!((b.w().max(b.h()) - 40.0).abs() < 0.3, "{} {}", b.w(), b.h());
        // a typo suggests names
        let err = srv.call("adicionar_forma", &json!({"tipo": "borbolet"})).unwrap_err();
        assert!(err.contains("borboleta"), "{err}");
        assert_eq!(srv.items.len(), 4);
    }

    /// Etapa 9: rounded rectangle and arcs keep editable measures.
    #[test]
    fn rounded_rect_and_arc_measures() {
        let mut srv = Server::default();
        let msg = ok(&mut srv, 1, "adicionar_forma", json!({"tipo": "retangulo", "largura": 40, "altura": 20, "raio_canto": 50, "rotacao": 30}));
        assert!(msg.contains("arredondado"), "{msg}");
        ok(&mut srv, 2, "adicionar_forma", json!({"tipo": "leque", "largura": 30, "x": 40}));
        ok(&mut srv, 3, "adicionar_forma", json!({"tipo": "arco", "largura": 30, "x": -40, "angulo_inicial": 0, "angulo_final": 270}));
        let Body::Shape(s) = &srv.items[2].body else { panic!() };
        assert!(!s.is_closed() && s.sew.fill == FillKind::None && s.sew.line != LineKind::None, "open arc must be a line");
        let list = ok(&mut srv, 4, "listar_objetos", json!({}));
        assert!(list.contains("raio_canto") && list.contains("leque"), "{list}");
        // radius clamped to half the short side, and rotation kept
        let Body::Shape(s) = &srv.items[0].body else { panic!() };
        let Some(Prim::RoundRect { r, .. }) = s.live_param().map(|p| p.prim) else { panic!() };
        assert!((r - 10.0).abs() < 1e-9);
        let before = srv.items[0].bbox();
        ok(&mut srv, 5, "editar_forma", json!({"objetos": [1], "raio_canto": 0}));
        let after = srv.items[0].bbox();
        assert!(after.w() > before.w(), "square corners of a rotated rectangle reach further");
        assert!((after.center().x - before.center().x).abs() < 1e-6);
        // moving keeps the measures editable
        ok(&mut srv, 6, "mover_objetos", json!({"objetos": [2], "dx": 5}));
        ok(&mut srv, 7, "editar_forma", json!({"objetos": [2], "tipo_arco": "corda", "angulo_final": 90}));
        let Body::Shape(s) = &srv.items[1].body else { panic!() };
        assert!(matches!(s.live_param().map(|p| p.prim), Some(Prim::Arc { kind: ArcKind::Chord, .. })));
        assert!((srv.items[1].bbox().center().x - 45.0).abs() < 15.0);
        // wrong measure for the kind is refused without changing anything
        assert!(srv.call("editar_forma", &json!({"objetos": [2], "raio_canto": 3})).is_err());
        ok(&mut srv, 8, "desfazer", json!({}));
        let Body::Shape(s) = &srv.items[1].body else { panic!() };
        assert!(matches!(s.live_param().map(|p| p.prim), Some(Prim::Arc { kind: ArcKind::Fan, .. })));
    }

    /// Etapas 6-8: lock, weld, intersection, lines, copies, flower, hole.
    #[test]
    fn arrange_and_shape_tools() {
        let mut srv = Server::default();
        ok(&mut srv, 1, "adicionar_forma", json!({"tipo": "retangulo", "largura": 20, "altura": 20, "x": 0, "y": 0}));
        ok(&mut srv, 2, "adicionar_forma", json!({"tipo": "retangulo", "largura": 20, "altura": 20, "x": 10, "y": 0}));
        // locked objects stay out of "todos"
        ok(&mut srv, 3, "travar_objetos", json!({"objetos": [1]}));
        assert!(srv.items[0].locked);
        ok(&mut srv, 4, "mover_objetos", json!({"objetos": "todos", "dx": 5}));
        assert!((srv.items[0].bbox().center().x).abs() < 1e-6, "locked object moved");
        assert!((srv.items[1].bbox().center().x - 15.0).abs() < 1e-6);
        assert!(ok(&mut srv, 6, "listar_objetos", json!({})).contains("travado"));
        ok(&mut srv, 5, "travar_objetos", json!({"objetos": "todos", "travar": false}));
        assert!(!srv.items[0].locked);
        // weld into one, then undo
        ok(&mut srv, 7, "unir", json!({"objetos": [1, 2]}));
        assert_eq!(srv.items.len(), 1);
        assert!((srv.items[0].bbox().w() - 35.0).abs() < 0.1);
        ok(&mut srv, 8, "desfazer", json!({}));
        assert_eq!(srv.items.len(), 2);
        ok(&mut srv, 9, "intersecao", json!({"objetos": [1, 2]}));
        assert!((srv.items[0].bbox().w() - 5.0).abs() < 0.1);
        // parallel lines right after the shape
        let msg = ok(&mut srv, 10, "linhas_paralelas", json!({"objetos": [1], "distancia": 2, "quantidade": 2}));
        assert!(msg.contains("2 linha"), "{msg}");
        assert_eq!(srv.items.len(), 3);
        ok(&mut srv, 11, "regiao_para_linha", json!({"objetos": [1]}));
        let Body::Shape(sh) = &srv.items[0].body else { panic!() };
        assert_eq!(sh.sew.fill, FillKind::None);
        ok(&mut srv, 12, "dividir_no_ponto", json!({"objeto": 1, "ponto": 2}));
        let Body::Shape(sh) = &srv.items[0].body else { panic!() };
        assert!(!sh.paths[0].closed);
        // copies
        ok(&mut srv, 13, "novo_desenho", json!({}));
        ok(&mut srv, 14, "adicionar_forma", json!({"tipo": "elipse", "largura": 6, "altura": 14, "x": 0, "y": -20}));
        ok(&mut srv, 15, "copiar_em_grade", json!({"objetos": [1], "linhas": 2, "colunas": 3}));
        assert_eq!(srv.items.len(), 6);
        ok(&mut srv, 16, "copiar_em_linha", json!({"objetos": [1], "quantidade": 2, "angulo": 90}));
        ok(&mut srv, 17, "copiar_espelhado", json!({"objetos": [1], "lado": "esquerda"}));
        ok(&mut srv, 18, "copiar_em_circulo", json!({"objetos": [1], "quantidade": 8, "raio": 25}));
        assert_eq!(srv.items.len(), 6 + 2 + 1 + 7);
        assert_eq!(call(&mut srv, 19, "copiar_espelhado", json!({"objetos": [1], "lado": "meio"}))["isError"], true);
        ok(&mut srv, 20, "novo_desenho", json!({}));
        ok(&mut srv, 21, "adicionar_forma", json!({"tipo": "elipse", "largura": 6, "altura": 14, "x": 0, "y": -10}));
        let msg = ok(&mut srv, 22, "padrao_floral", json!({"objetos": [1], "petalas": 6}));
        assert!(msg.contains("unida"), "{msg}");
        assert_eq!(srv.items.len(), 1);
        // hole sewing is a sewing option
        ok(&mut srv, 23, "definir_costura", json!({"objetos": [1], "furo": true}));
        let Body::Shape(sh) = &srv.items[0].body else { panic!() };
        assert!(sh.sew.skip_under);
    }

    #[test]
    fn manual_lines_are_checked() {
        let mut srv = Server::default();
        ok(&mut srv, 1, "adicionar_forma", json!({"tipo": "retangulo", "largura": 40, "altura": 10}));
        let msg = ok(&mut srv, 2, "definir_costura", json!({"objetos": [1], "linhas_orientacao": [[-15, -8, -12, 8], [-14, -8, -11, 8], [10, -8, 14, 8], [0, 0, 5, 20]]}));
        assert!(msg.contains("2 recusada"), "{msg}");
        assert!(msg.contains("4 recusada"), "{msg}");
        let Body::Shape(sh) = &srv.items[0].body else { panic!() };
        assert_eq!(sh.guides.len(), 2);
        assert_eq!(sh.sew.dir_mode, DirMode::Manual);
    }

    #[test]
    fn knife_cuts_objects_in_pieces() {
        let mut srv = Server::default();
        ok(&mut srv, 1, "adicionar_forma", json!({"tipo": "circulo", "largura": 30}));
        ok(&mut srv, 2, "adicionar_forma", json!({"tipo": "retangulo", "x": 40, "largura": 10, "altura": 10}));
        let msg = ok(&mut srv, 3, "cortar_com_faca", json!({"linha": [0, -25, 0, 25]}));
        assert!(msg.contains("pedaços 1–2"), "{msg}");
        assert_eq!(srv.items.len(), 3);
        // a line that stays inside cuts nothing and says why
        let r = call(&mut srv, 4, "cortar_com_faca", json!({"linha": [[-2, 0], [2, 0]]}));
        assert_eq!(r["isError"], true);
        // a zigzag through the rectangle (now object 3)
        ok(&mut srv, 5, "cortar_com_faca", json!({"objetos": [3], "linha": [[35, -10], [40, 0], [45, 10]]}));
        assert_eq!(srv.items.len(), 4);
    }

    /// The acceptance test from the plan: an original flower made only with
    /// the tools (petals in two tones, centre, leaves with manual direction,
    /// satin stem), exported and read back; preview in shots/flor_mcp.png.
    #[test]
    fn agent_draws_a_flower() {
        let _guard = CustomGuard::lock();
        let mut srv = Server::default();
        ok(&mut srv, 1, "novo_desenho", json!({"largura_bastidor": 100, "altura_bastidor": 100, "nome": "flor"}));
        // stem and leaves first (behind)
        ok(&mut srv, 2, "adicionar_forma", json!({"tipo": "curva", "pontos": [[0, 8], [-3, 22], [2, 36], [0, 44]], "linha": "cetim", "largura_cetim": 2.5, "cor": "#2e7d32", "nome": "Caule"}));
        let leaf = |srv: &mut Server, id: u64, cx: f64, ang: f64| {
            ok(srv, id, "adicionar_forma", json!({"tipo": "elipse", "x": cx, "y": 30, "largura": 22, "altura": 9, "rotacao": ang, "cor": "#43a047", "nome": "Folha"}));
            let n = srv.items.len();
            let (s, c) = ang.to_radians().sin_cos();
            // lines across the leaf, slanted like veins
            let lines: Vec<Value> = [-6.0, 0.0, 6.0]
                .iter()
                .map(|t: &f64| {
                    let m = p(cx + t * c, 30.0 + t * s);
                    let d = p(-s, c).rotate(0.5 * t.signum());
                    json!([m.x - d.x * 9.0, m.y - d.y * 9.0, m.x + d.x * 9.0, m.y + d.y * 9.0])
                })
                .collect();
            ok(srv, id + 1, "definir_costura", json!({"objetos": [n], "linhas_orientacao": lines}))
        };
        leaf(&mut srv, 3, -11.0, -25.0);
        leaf(&mut srv, 5, 11.0, 25.0);
        // petals: back ring darker, front ring lighter
        let mut svg = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="60mm" viewBox="-30 -30 60 60">"#);
        for k in 0..8 {
            let a = k as f64 * 45.0 + 22.5;
            svg.push_str(&format!(r##"<ellipse cx="0" cy="-15" rx="6" ry="13" fill="#c2185b" transform="rotate({a})"/>"##));
        }
        for k in 0..8 {
            let a = k as f64 * 45.0;
            svg.push_str(&format!(r##"<ellipse cx="0" cy="-12" rx="5" ry="11" fill="#f48fb1" transform="rotate({a})"/>"##));
        }
        svg.push_str(r##"<circle cx="0" cy="0" r="7" fill="#fbc02d"/></svg>"##);
        let msg = ok(&mut srv, 7, "adicionar_svg", json!({"svg": svg, "centro_x": 0, "centro_y": -10, "nome": "Pétala", "agrupar": true}));
        assert!(msg.contains("Objeto(s) criado(s)"));
        let st = ok(&mut srv, 8, "estatisticas", json!({}));
        assert!(st.contains("\"cabe_no_bastidor\": true"), "{st}");
        let pv = call(&mut srv, 9, "previa", json!({"largura_px": 700}));
        let data = pv["content"][0]["data"].as_str().unwrap().to_string();
        let _ = std::fs::create_dir_all("shots");
        let png = render::png(&render::render(
            &srv.runs(),
            &render::View {
                area: BBox { min: p(-45.0, -45.0), max: p(45.0, 50.0) },
                width_px: 700,
                realistic: true,
                hoop: None,
                look: render::Look::default(),
                cuts: false,
                jumps: false,
                picture: None,
            },
        ));
        std::fs::write("shots/flor_mcp.png", png).unwrap();
        assert!(data.len() > 1000);
        let f = tmp("flor.pes");
        let _ = std::fs::remove_file(&f);
        ok(&mut srv, 10, "exportar_pes", json!({"caminho": f.to_string_lossy()}));
        let back = pes::read_pes(&std::fs::read(&f).unwrap()).unwrap();
        let mut colors: Vec<u8> = back.runs.iter().map(|r| r.color).collect();
        colors.sort();
        colors.dedup();
        assert!(colors.len() >= 4, "colours: {colors:?}");
        let n: usize = back.runs.iter().map(|r| r.segs.iter().map(|s| s.len()).sum::<usize>()).sum();
        assert!(n > 3000, "only {n} stitches");
    }

    #[test]
    fn order_and_look() {
        let _guard = CustomGuard::lock();
        let mut srv = Server::default();
        // 1: red left, 2: blue overlapping red, 3: red right, 4: green far
        ok(&mut srv, 1, "adicionar_forma", json!({"tipo": "retangulo", "largura": 12, "altura": 12, "x": -20, "cor": 5, "nome": "A"}));
        ok(&mut srv, 2, "adicionar_forma", json!({"tipo": "retangulo", "largura": 12, "altura": 12, "x": -16, "cor": 2, "nome": "B"}));
        ok(&mut srv, 3, "adicionar_forma", json!({"tipo": "retangulo", "largura": 12, "altura": 12, "x": 20, "cor": 5, "nome": "C"}));
        ok(&mut srv, 4, "adicionar_forma", json!({"tipo": "retangulo", "largura": 12, "altura": 12, "x": 45, "cor": 37, "nome": "D"}));
        // move several together with objetos + posicao
        let msg = ok(&mut srv, 5, "ordem_de_costura", json!({"objetos": [1, 3], "posicao": "ultimo"}));
        assert!(msg.contains("3 a 4"), "{msg}");
        let names: Vec<&str> = srv.items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["B", "D", "A", "C"]);
        ok(&mut srv, 6, "ordem_de_costura", json!({"objetos": [2, 4], "posicao": 1}));
        let names: Vec<&str> = srv.items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["D", "C", "B", "A"]);
        // otimizar_ordem with explicit colour order: red (5), green (37), blue (2)
        let msg = ok(&mut srv, 7, "otimizar_ordem", json!({"cores": [5, 37, 2]}));
        assert!(msg.contains("mantida") && msg.contains("2 objeto(s) sobreposto(s)"), "{msg}");
        let names: Vec<&str> = srv.items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["C", "A", "D", "B"]);
        // already grouped: says so and leaves no undo checkpoint
        let undo_before = srv.undo.len();
        let msg = ok(&mut srv, 8, "otimizar_ordem", json!({"cores": [5, 37, 2]}));
        assert!(msg.contains("já estava agrupada"), "{msg}");
        assert_eq!(srv.undo.len(), undo_before);
        // invalid colour code
        assert!(srv.call("otimizar_ordem", &json!({"cores": [99]})).is_err());
        // preview with all new params + tiny PNG reference picture
        let pic_path = tmp("ref_bg.png");
        let tiny = image::RgbImage::from_pixel(4, 4, image::Rgb([200, 100, 50]));
        std::fs::write(&pic_path, render::png(&tiny)).unwrap();
        let pv = call(
            &mut srv,
            9,
            "previa",
            json!({
                "largura_px": 240,
                "realista": true,
                "espessura_linha_mm": 0.6,
                "brilho": 150,
                "luz_graus": 90,
                "cortes": true,
                "saltos": true,
                "imagem_fundo": {
                    "caminho": pic_path.to_string_lossy(),
                    "largura_mm": 60,
                    "centro_x": 0,
                    "centro_y": 0,
                    "opacidade": 0.4,
                    "por_cima": false
                }
            }),
        );
        assert_eq!(pv["isError"], false, "{pv}");
        assert_eq!(pv["content"][0]["type"], "image");
        let note = pv["content"][1]["text"].as_str().unwrap();
        assert!(note.contains("Cortes marcados:"), "{note}");
        // errors: out-of-range and wrong-typed values
        assert!(srv.call("previa", &json!({"brilho": 300})).is_err());
        assert!(srv.call("previa", &json!({"cortes": "sim"})).is_err());
        assert!(srv.call("previa", &json!({"espessura_linha_mm": 2.0})).is_err());
        assert!(srv.call("previa", &json!({"imagem_fundo": {"caminho": pic_path.to_string_lossy(), "opacidade": 0.01}})).is_err());
        assert!(srv.call("previa", &json!({"imagem_fundo": {"opacidade": 0.5}})).is_err());
    }

    #[test]
    fn trims_by_agent() {
        let _guard = CustomGuard::lock();
        let mut srv = Server::default();
        assert!(tools().iter().any(|t| t["name"] == "cortes_de_linha"));
        // object 1 has two pieces 10 mm apart; object 2 (same colour) starts 25 mm away
        srv.items.push(Item::stitches("A", vec![Run::new(5, vec![vec![p(-30.0, 0.0), p(-25.0, 0.0)], vec![p(-15.0, 0.0), p(-10.0, 0.0)]])]));
        srv.items.push(Item::stitches("B", vec![Run::new(5, vec![vec![p(15.0, 0.0), p(20.0, 0.0)]])]));

        // query with no params reports default rule and cut count
        let msg = ok(&mut srv, 1, "cortes_de_linha", json!({}));
        assert!(msg.contains("sempre") && msg.contains("2.0 mm") && msg.contains("Cortes no desenho atual: 2"), "{msg}");
        let st = ok(&mut srv, 2, "estatisticas", json!({}));
        assert!(st.contains("\"cortes\": 2") && st.contains("\"quando\": \"sempre\""), "{st}");

        // between objects: only the 25 mm jump between A and B is cut
        let msg = ok(&mut srv, 3, "cortes_de_linha", json!({"quando": "entre_objetos"}));
        assert!(msg.contains("entre_objetos") && msg.contains("Cortes no desenho atual: 1"), "{msg}");

        // minimum jump length: 15 mm skips the 10 mm jump, keeps the 25 mm jump
        let msg = ok(&mut srv, 4, "cortes_de_linha", json!({"quando": "sempre", "minimo_mm": 15}));
        assert!(msg.contains("15.0 mm") && msg.contains("Cortes no desenho atual: 1"), "{msg}");

        // never: 0 cuts
        let msg = ok(&mut srv, 5, "cortes_de_linha", json!({"quando": "nunca"}));
        assert!(msg.contains("nunca") && msg.contains("Cortes no desenho atual: 0"), "{msg}");
        let st = ok(&mut srv, 6, "estatisticas", json!({}));
        assert!(st.contains("\"cortes\": 0") && st.contains("\"quando\": \"nunca\""), "{st}");

        // invalid params fail cleanly without changing current trims
        let before = srv.trims;
        assert!(srv.call("cortes_de_linha", &json!({"quando": "as_vezes"})).is_err());
        assert!(srv.call("cortes_de_linha", &json!({"quando": 1})).is_err());
        assert!(srv.call("cortes_de_linha", &json!({"minimo_mm": 1.0})).is_err());
        assert!(srv.call("cortes_de_linha", &json!({"minimo_mm": 60.0})).is_err());
        assert_eq!(srv.trims, before);

        // saved and opened again with the project, reset by novo_desenho
        ok(&mut srv, 7, "cortes_de_linha", json!({"quando": "entre_objetos", "minimo_mm": 12.5}));
        let f = tmp("cortes.bordado");
        let _ = std::fs::remove_file(&f);
        ok(&mut srv, 8, "salvar_projeto", json!({"caminho": f.to_string_lossy()}));
        let mut other = Server::default();
        ok(&mut other, 9, "abrir", json!({"caminho": f.to_string_lossy()}));
        assert_eq!(other.trims, Trims { quando: TrimWhen::BetweenObjects, minimo_mm: 12.5 });
        ok(&mut other, 10, "novo_desenho", json!({}));
        assert_eq!(other.trims, Trims::default());

        // old project JSON without `cortes` opens with the default
        let old: Project = serde_json::from_str(r#"{"format": "bordado-1", "hoop": {"w": 100, "h": 100}, "items": []}"#).unwrap();
        assert_eq!(old.cortes, Trims::default());
    }

    #[test]
    fn export_and_open_formats() {
        let _guard = CustomGuard::lock();
        let mut srv = Server::default();
        assert!(tools().iter().any(|t| t["name"] == "exportar_bordado"));
        ok(&mut srv, 1, "adicionar_forma", json!({"tipo": "retangulo", "largura": 12, "altura": 12, "x": -15, "cor": 5}));
        ok(&mut srv, 2, "adicionar_forma", json!({"tipo": "retangulo", "largura": 12, "altura": 12, "x": 15, "cor": 2}));

        // format inferred from .dst extension; answer lists colours in order
        let f_dst = tmp("saida_fmt.dst");
        let _ = std::fs::remove_file(&f_dst);
        let msg = ok(&mut srv, 3, "exportar_bordado", json!({"caminho": f_dst.to_string_lossy()}));
        assert!(msg.contains("DST") && msg.contains("Vermelho") && msg.contains("Azul"), "{msg}");
        assert!(f_dst.exists());

        // must not overwrite without sobrescrever
        assert_eq!(call(&mut srv, 4, "exportar_bordado", json!({"caminho": f_dst.to_string_lossy()}))["isError"], true);

        // mismatched format and extension, unknown format, bad saltos_corte
        assert!(srv.call("exportar_bordado", &json!({"caminho": f_dst.to_string_lossy(), "formato": "jef", "sobrescrever": true})).is_err());
        assert!(srv.call("exportar_bordado", &json!({"caminho": tmp("x").to_string_lossy(), "formato": "xyz"})).is_err());
        assert!(srv.call("exportar_bordado", &json!({"caminho": f_dst.to_string_lossy(), "saltos_corte": 0, "sobrescrever": true})).is_err());
        assert!(srv.call("exportar_bordado", &json!({"caminho": f_dst.to_string_lossy(), "saltos_corte": 11, "sobrescrever": true})).is_err());
        assert!(srv.call("exportar_bordado", &json!({"caminho": f_dst.to_string_lossy(), "saltos_corte": 2.5, "sobrescrever": true})).is_err());

        // no extension and no formato defaults to PES
        let f_bare = tmp("saida_padrao");
        let f_bare_pes = tmp("saida_padrao.pes");
        let _ = std::fs::remove_file(&f_bare_pes);
        let msg = ok(&mut srv, 5, "exportar_bordado", json!({"caminho": f_bare.to_string_lossy()}));
        assert!(msg.contains("PES") && f_bare_pes.exists(), "{msg}");

        // open DST without cores_blocos: reports blocks, used colours and how to change them
        let mut other = Server::default();
        let msg = ok(&mut other, 6, "abrir", json!({"caminho": f_dst.to_string_lossy()}));
        assert!(msg.contains("2 bloco") && msg.contains("cores_blocos") && msg.contains("definir_cor"), "{msg}");

        // open DST with cores_blocos applies the requested colours
        let msg = ok(&mut other, 7, "abrir", json!({"caminho": f_dst.to_string_lossy(), "cores_blocos": [11, 7]}));
        assert!(msg.contains("Ouro escuro") && msg.contains("Magenta"), "{msg}");
        assert_eq!(other.items.len(), 2);
        assert_eq!(other.items[0].colors(), vec![11]);
        assert_eq!(other.items[1].colors(), vec![7]);

        // bad params on abrir
        assert!(other.call("abrir", &json!({"caminho": f_dst.to_string_lossy(), "cores_blocos": [0]})).is_err());
        assert!(other.call("abrir", &json!({"caminho": f_dst.to_string_lossy(), "cores_blocos": [65]})).is_err());
        assert!(other.call("abrir", &json!({"caminho": f_dst.to_string_lossy(), "cores_blocos": [1.5]})).is_err());
        assert!(other.call("abrir", &json!({"caminho": f_dst.to_string_lossy(), "cores_blocos": "vermelho"})).is_err());
        assert!(other.call("abrir", &json!({"caminho": f_dst.to_string_lossy(), "saltos_corte": 0})).is_err());
        assert!(other.call("abrir", &json!({"caminho": f_dst.to_string_lossy(), "saltos_corte": 15})).is_err());

        // old project JSON without `uncut` on Run opens cleanly, and `uncut` round-trips when present
        let old: Project = serde_json::from_str(
            r#"{"format":"bordado-1","hoop":{"w":100,"h":100},"items":[{"name":"imp","visible":true,"body":{"Stitches":[{"color":5,"segs":[[{"x":0.0,"y":0.0},{"x":5.0,"y":0.0}]]}]}}]}"#,
        )
        .unwrap();
        let Body::Stitches(runs) = &old.items[0].body else { panic!() };
        assert!(runs[0].uncut.is_empty());

        let with_uncut = Run { color: 5, segs: vec![vec![p(0.0, 0.0), p(5.0, 0.0)], vec![p(15.0, 0.0), p(20.0, 0.0)]], uncut: vec![1], tied: false };
        let back: Run = serde_json::from_str(&serde_json::to_string(&with_uncut).unwrap()).unwrap();
        assert_eq!(back.uncut, vec![1]);
    }

    fn tiny_wmf() -> Vec<u8> {
        let mut recs = Vec::new();
        let mut rec = |func: u16, words: &[u16]| {
            let size_words = (3 + words.len()) as u32;
            recs.extend_from_slice(&size_words.to_le_bytes());
            recs.extend_from_slice(&func.to_le_bytes());
            for &w in words {
                recs.extend_from_slice(&w.to_le_bytes());
            }
        };
        rec(0x020B, &[0, 0]);
        rec(0x020C, &[1000, 1000]);
        rec(0x02FC, &[0, 0x00FF, 0x0000, 0]);
        rec(0x012D, &[0]);
        rec(0x041B, &[800, 800, 200, 200]);
        rec(0x0000, &[]);

        let total_words = (9 + recs.len() / 2) as u32;
        let mut body = Vec::with_capacity(18 + recs.len());
        body.extend_from_slice(&1u16.to_le_bytes());
        body.extend_from_slice(&9u16.to_le_bytes());
        body.extend_from_slice(&0x0300u16.to_le_bytes());
        body.extend_from_slice(&total_words.to_le_bytes());
        body.extend_from_slice(&1u16.to_le_bytes());
        body.extend_from_slice(&7u32.to_le_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        body.extend_from_slice(&recs);

        let mut out = Vec::with_capacity(22 + body.len());
        out.extend_from_slice(&0x9AC6CDD7u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0i16.to_le_bytes());
        out.extend_from_slice(&0i16.to_le_bytes());
        out.extend_from_slice(&1000i16.to_le_bytes());
        out.extend_from_slice(&1000i16.to_le_bytes());
        out.extend_from_slice(&1440u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        let mut chk = 0u16;
        for chunk in out.chunks_exact(2) {
            chk ^= u16::from_le_bytes([chunk[0], chunk[1]]);
        }
        out.extend_from_slice(&chk.to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn more_formats_batch_wmf_and_bmp() {
        let mut srv = Server::default();
        let list = tools();
        assert!(list.iter().any(|t| t["name"] == "converter_pasta"));
        let exp_tool = list.iter().find(|t| t["name"] == "exportar_bordado").unwrap();
        let enum_vals: Vec<&str> = exp_tool["inputSchema"]["properties"]["formato"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        for f in formats::Format::ALL {
            assert_eq!(enum_vals.contains(&f.ext()), f.can_write(), "format {}", f.ext());
        }

        ok(&mut srv, 1, "adicionar_forma", json!({"tipo": "retangulo", "largura": 12, "altura": 12, "x": -12, "cor": 5}));
        ok(&mut srv, 2, "adicionar_forma", json!({"tipo": "retangulo", "largura": 12, "altura": 12, "x": 12, "cor": 2}));

        // export and reopen a new format (HUS)
        let f_hus = tmp("novo_fmt.hus");
        let _ = std::fs::remove_file(&f_hus);
        let msg = ok(&mut srv, 3, "exportar_bordado", json!({"caminho": f_hus.to_string_lossy(), "formato": "hus"}));
        assert!(msg.contains("HUS") && f_hus.exists(), "{msg}");
        let mut other = Server::default();
        let msg = ok(&mut other, 4, "abrir", json!({"caminho": f_hus.to_string_lossy()}));
        assert!(msg.contains("aberto"), "{msg}");
        assert_eq!(other.items.len(), 2);

        // PHC is read-only and refused by exportar_bordado
        assert!(srv.call("exportar_bordado", &json!({"caminho": tmp("ro.phc").to_string_lossy()})).is_err());
        assert!(srv.call("exportar_bordado", &json!({"caminho": tmp("ro_fmt").to_string_lossy(), "formato": "phc"})).is_err());

        // converter_pasta on a temp folder with two PES files
        let bdir = std::env::temp_dir().join(format!("openstitch-mcp-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&bdir);
        std::fs::create_dir_all(&bdir).unwrap();
        ok(&mut srv, 5, "exportar_pes", json!({"caminho": bdir.join("um.pes").to_string_lossy()}));
        ok(&mut srv, 6, "exportar_pes", json!({"caminho": bdir.join("dois.pes").to_string_lossy()}));
        let msg = ok(&mut srv, 7, "converter_pasta", json!({"pasta": bdir.to_string_lossy(), "formato": "dst"}));
        assert!(msg.contains("2") && msg.contains("DST"), "{msg}");
        assert!(bdir.join("convertidos-dst").join("um.dst").exists());
        assert!(bdir.join("convertidos-dst").join("dois.dst").exists());
        assert!(srv.call("converter_pasta", &json!({"pasta": bdir.to_string_lossy(), "formato": "phc"})).is_err());
        let _ = std::fs::remove_dir_all(&bdir);

        // abrir a tiny WMF built in the test
        let f_wmf = tmp("quadro.wmf");
        std::fs::write(&f_wmf, tiny_wmf()).unwrap();
        let mut wmf_srv = Server::default();
        let msg = ok(&mut wmf_srv, 8, "abrir", json!({"caminho": f_wmf.to_string_lossy()}));
        assert!(msg.contains("aberto") && !wmf_srv.items.is_empty(), "{msg}");

        // abrir a BMP made with the image crate
        let f_bmp = tmp("quadro.bmp");
        let mut bmp = image::RgbImage::from_pixel(24, 24, image::Rgb([255, 255, 255]));
        for y in 6..18 {
            for x in 6..18 {
                bmp.put_pixel(x, y, image::Rgb([220, 30, 30]));
            }
        }
        bmp.save(&f_bmp).unwrap();
        let mut bmp_srv = Server::default();
        let msg = ok(&mut bmp_srv, 9, "abrir", json!({"caminho": f_bmp.to_string_lossy()}));
        assert!(msg.contains("aberto") && !bmp_srv.items.is_empty(), "{msg}");
    }

    #[test]
    fn charts_colors_and_conversion() {
        let _guard = CustomGuard::lock();
        let mut srv = Server::default();
        let list = tools();
        for name in ["listar_cartelas", "usar_cartela", "listar_linhas", "definir_tecido", "definir_maquina"] {
            assert!(list.iter().any(|t| t["name"] == name), "missing tool {name}");
        }

        // listar_cartelas lists OpenColours and the classic chart
        let ch = ok(&mut srv, 1, "listar_cartelas", json!({}));
        assert!(ch.contains("OpenColours") && ch.contains(threads::CLASSIC_NAME), "{ch}");
        assert!(ch.contains("(do programa)") && ch.contains("[em uso]"), "{ch}");

        // listar_linhas shows current chart (OpenColours) or named chart
        let oc_lines = ok(&mut srv, 2, "listar_linhas", json!({}));
        assert!(oc_lines.contains("OpenColours") && oc_lines.contains("OC012"), "{oc_lines}");
        let cl_lines = ok(&mut srv, 3, "listar_linhas", json!({"cartela": "classica"}));
        assert!(cl_lines.contains(threads::CLASSIC_NAME) && cl_lines.contains("Vermelho"), "{cl_lines}");

        // definir_cor with "OC012" gives a custom slot with that code
        ok(&mut srv, 4, "adicionar_forma", json!({"tipo": "retangulo", "largura": 15, "altura": 15}));
        let msg = ok(&mut srv, 5, "definir_cor", json!({"objetos": [1], "cor": "OC012"}));
        assert!(msg.contains("OC012"), "{msg}");
        let c_oc = srv.items[0].colors()[0];
        assert!(c_oc >= threads::FIRST_CUSTOM && threads::is_custom(c_oc), "slot {c_oc}");
        assert_eq!(threads::code(c_oc), "OC012");
        let listed = ok(&mut srv, 6, "listar_objetos", json!({}));
        assert!(listed.contains("\"codigo_cartela\": \"OC012\"") && listed.contains("\"cartela\": \"OpenColours\""), "{listed}");

        // "#ff0000" gives the nearest OpenColours red
        ok(&mut srv, 7, "definir_cor", json!({"objetos": [1], "cor": "#ff0000"}));
        let c_red = srv.items[0].colors()[0];
        assert!(c_red >= threads::FIRST_CUSTOM && threads::is_custom(c_red), "slot {c_red}");
        let oc = charts::opencolours();
        let want_red = charts::slot_for_entry(&oc, charts::nearest_in(&oc, [255, 0, 0]).unwrap()).unwrap();
        assert_eq!(c_red, want_red);
        let rgb = threads::rgb(c_red);
        assert!(rgb[0] > rgb[1] && rgb[0] > rgb[2], "not red: {rgb:?}");

        // integer 5 is still classic slot 5
        let msg = ok(&mut srv, 8, "definir_cor", json!({"objetos": [1], "cor": 5}));
        assert!(msg.contains("005") && msg.contains("Vermelho"), "{msg}");
        assert_eq!(srv.items[0].colors()[0], 5);
        assert!(!threads::is_custom(5));

        // usar_cartela without converter keeps existing colours
        let msg = ok(&mut srv, 9, "usar_cartela", json!({"cartela": "classica"}));
        assert!(msg.contains("converter=true"), "{msg}");
        assert_eq!(srv.items[0].colors()[0], 5);

        // usar_cartela with converter=true moves classic slots to custom slots (and undo restores)
        ok(&mut srv, 10, "adicionar_forma", json!({"tipo": "retangulo", "largura": 15, "altura": 15, "x": 25, "cor": 2}));
        assert_eq!(srv.items[0].colors()[0], 5);
        assert_eq!(srv.items[1].colors()[0], 2);
        let msg = ok(&mut srv, 11, "usar_cartela", json!({"cartela": "opencolours", "converter": true}));
        assert!(msg.contains("2 cores trocadas:") && msg.contains("→"), "{msg}");
        let c0 = srv.items[0].colors()[0];
        let c1 = srv.items[1].colors()[0];
        assert!(c0 >= threads::FIRST_CUSTOM && threads::is_custom(c0));
        assert!(c1 >= threads::FIRST_CUSTOM && threads::is_custom(c1));
        assert_eq!(threads::linha(c0).cartela, "OpenColours");
        assert_eq!(threads::linha(c1).cartela, "OpenColours");

        // undo restores classic slots
        ok(&mut srv, 12, "desfazer", json!({}));
        assert_eq!(srv.items[0].colors()[0], 5);
        assert_eq!(srv.items[1].colors()[0], 2);

        // convert again, reorder by chart code, and round-trip via .bordado
        ok(&mut srv, 13, "usar_cartela", json!({"cartela": "opencolours", "converter": true}));
        let code0 = threads::code(srv.items[0].colors()[0]);
        let code1 = threads::code(srv.items[1].colors()[0]);
        ok(&mut srv, 14, "otimizar_ordem", json!({"cores": [code1, code0]}));
        assert_eq!(threads::code(srv.items[0].colors()[0]), code1);

        let f = tmp("cartela_custom.bordado");
        let _ = std::fs::remove_file(&f);
        ok(&mut srv, 15, "definir_tecido", json!({"tecido": "malha"}));
        ok(&mut srv, 16, "salvar_projeto", json!({"caminho": f.to_string_lossy()}));
        threads::set_custom(Default::default());
        let mut other = Server::default();
        ok(&mut other, 17, "abrir", json!({"caminho": f.to_string_lossy()}));
        assert_eq!(other.tecido, Tecido::Malha);
        assert_eq!(threads::code(other.items[0].colors()[0]), code1);
        assert!(threads::is_custom(other.items[0].colors()[0]));
    }

    #[test]
    fn fabric_and_machine_tools() {
        let mut srv = Server::default();

        // list fabrics without argument
        let list = ok(&mut srv, 1, "definir_tecido", json!({}));
        assert!(list.contains("fino") && list.contains("toalha") && list.contains("[atual]"), "{list}");

        // definir_tecido toalha raises the stitch count of a filled shape
        ok(&mut srv, 2, "adicionar_forma", json!({"tipo": "retangulo", "largura": 20, "altura": 20}));
        let medio_stitches = stitch::stats(&srv.runs()).stitches;
        let msg = ok(&mut srv, 3, "definir_tecido", json!({"tecido": "toalha"}));
        assert!(msg.contains("Toalha"), "{msg}");
        assert_eq!(srv.tecido, Tecido::Toalha);
        let toalha_stitches = stitch::stats(&srv.runs()).stitches;
        assert!(toalha_stitches > medio_stitches, "expected toalha ({toalha_stitches}) > medio ({medio_stitches})");
        let st = ok(&mut srv, 4, "estatisticas", json!({}));
        assert!(st.contains("\"tecido\": \"toalha\"") && st.contains("\"maquina\": \"qualquer\""), "{st}");
        assert!(srv.call("definir_tecido", &json!({"tecido": "seda_falsa"})).is_err());

        // list machines without argument
        let mlist = ok(&mut srv, 5, "definir_maquina", json!({}));
        assert!(mlist.contains("qualquer") && mlist.contains("pequena") && mlist.contains("[atual]"), "{mlist}");

        // definir_maquina pequena + a 130x180 hoop gives the warning
        let msg = ok(&mut srv, 6, "definir_maquina", json!({"maquina": "pequena"}));
        assert!(msg.contains("Atenção"), "{msg}");
        assert_eq!(srv.maquina, "pequena");
        let msg = ok(&mut srv, 7, "novo_desenho", json!({"largura_bastidor": 130, "altura_bastidor": 180}));
        assert!(msg.contains("Atenção: este bastidor é maior que a máquina escolhida"), "{msg}");
        let msg = ok(&mut srv, 8, "novo_desenho", json!({"largura_bastidor": 100, "altura_bastidor": 100}));
        assert!(!msg.contains("Atenção"), "{msg}");
        let st = ok(&mut srv, 9, "estatisticas", json!({}));
        assert!(st.contains("\"maquina\": \"pequena\""), "{st}");
        assert!(srv.call("definir_maquina", &json!({"maquina": "inexistente"})).is_err());
    }
}
