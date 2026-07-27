//! Docker Manager — app nativo de Windows (WinUI 3 via `windows-reactor`).
//!
//! Fase 0: janela + shell da UI. A camada Docker (`bollard`) entra na Fase 1;
//! ver `reference/docker.rs` (implementação já desacoplada de UI) e ROADMAP.md.

#![windows_subsystem = "windows"]

mod ui;

use windows_reactor::*;

fn main() -> Result<()> {
    // Deploy self-contained (ver build.rs): o runtime do Windows App SDK vem
    // junto do .exe, então não há `bootstrap()` aqui.
    App::new()
        .title("Docker Manager")
        .inner_size(1100.0, 720.0)
        .backdrop(Backdrop::Mica)
        .render(ui::home)
}
