//! OpenStitch: a light embroidery design editor for Linux.

mod agent_link;
mod app;
mod arrange;
mod assistant;
mod autosave;
mod batch;
mod boolean;
mod charts;
mod clip;
mod doc;
mod filedlg;
mod formats;
mod formats_more;
mod geom;
mod guided;
mod keys;
mod mcp;
mod measure;
mod ops;
mod pes;
mod prims;
mod render;
mod satin_auto;
mod scan;
mod shapelib;
mod stitch;
mod svgimp;
mod text;
mod threads;
mod trace;
mod vector;

use eframe::egui;
use std::path::PathBuf;

fn main() -> eframe::Result {
    let mut screenshot: Option<PathBuf> = None;
    let mut open: Vec<PathBuf> = Vec::new();
    let mut allow_agent = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--screenshot" {
            screenshot = args.next().map(PathBuf::from);
        } else if a == "--permitir-agente" {
            // like Arquivo → Permitir agente de IA, for this run only
            allow_agent = true;
        } else if a == "--mcp" {
            // server for AI agents: no window, MCP over standard input/output
            std::process::exit(mcp::run());
        } else if a == "--version" || a == "-V" {
            println!("openstitch {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        } else if a == "--help" || a == "-h" {
            println!("openstitch [arquivo.pes|svg|png|jpg|bordado] [--screenshot saida.png]");
            println!("openstitch --permitir-agente    abre permitindo o agente de IA só nesta vez");
            println!("openstitch --mcp    servidor MCP para agentes de IA (ex.: claude mcp add openstitch -- /caminho/openstitch --mcp)");
            println!("openstitch --version");
            println!("Documentação para agentes de IA: docs/AGENTES.md");
            return Ok(());
        } else {
            open.push(PathBuf::from(a));
        }
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("OpenStitch — editor de bordados")
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size([900.0, 600.0])
        .with_app_id("openstitch");
    if screenshot.is_some() {
        viewport = viewport.with_active(false);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "OpenStitch",
        options,
        Box::new(move |cc| {
            let mut a = app::App::new(cc, screenshot);
            for f in open {
                a.open_file(f);
            }
            if allow_agent {
                a.allow_agent_now();
            }
            Ok(Box::new(a))
        }),
    )
}
