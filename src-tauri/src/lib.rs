mod docker;

use docker::AppState;
use std::sync::Mutex;

/// Temporary connectivity check for the Rust↔frontend bridge (Fase 0).
#[tauri::command]
fn ping(name: &str) -> String {
  format!("pong: {name}")
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
  tauri::Builder::default()
    .manage(AppState {
      endpoint: Mutex::new(docker::default_endpoint()),
      generation: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
    })
    .invoke_handler(tauri::generate_handler![
      ping,
      docker::get_endpoint,
      docker::set_endpoint,
      docker::test_connection,
      docker::list_containers,
      docker::container_action,
      docker::remove_container,
      docker::watch_events,
    ])
    .setup(|app| {
      if cfg!(debug_assertions) {
        app.handle().plugin(
          tauri_plugin_log::Builder::default()
            .level(log::LevelFilter::Info)
            .build(),
        )?;
      }
      Ok(())
    })
    .run(tauri::generate_context!())
    .expect("error while running tauri application");
}
