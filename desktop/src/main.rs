#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod app;
mod characters;
mod data;
mod draft;
mod editors;
mod graph;
mod network;
mod theme;
mod views;
use clap::Parser;
use std::path::PathBuf;

#[derive(Parser, Clone)]
#[command(
    version,
    about = "A native workspace for agents, teams and shared work"
)]
pub struct Options {
    #[arg(long)]
    pub config: Option<PathBuf>,
    /// Read a synthetic/local snapshot for UI inspection; all mutations disabled.
    #[arg(long)]
    pub fixture: Option<PathBuf>,
    #[arg(long)]
    pub screenshot: Option<PathBuf>,
    #[arg(long, default_value_t = 5.0)]
    pub screenshot_after: f32,
    #[arg(long)]
    pub exit_after: Option<f32>,
    #[arg(long, default_value = "crew")]
    pub page: String,
    #[arg(long, default_value_t = 1440.0)]
    pub width: f32,
    #[arg(long, default_value_t = 960.0)]
    pub height: f32,
}
fn main() -> eframe::Result {
    let mut options = Options::parse();
    if options.config.is_none() {
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_default();
        options.config = Some(home.join(".config/agent-studio/client.json"));
    }
    let icon = image::load_from_memory(include_bytes!("../assets/agent-studio-256.png"))
        .expect("embedded application icon")
        .into_rgba8();
    let native = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([options.width, options.height])
            .with_min_inner_size([800.0, 560.0])
            .with_title("Agent Studio · Hybrid Workspace")
            .with_icon(eframe::egui::IconData {
                rgba: icon.into_raw(),
                width: 256,
                height: 256,
            }),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "Agent Studio",
        native,
        Box::new(move |cc| Ok(Box::new(app::StudioApp::new(cc, options)))),
    )
}
