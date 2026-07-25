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
      stats_gen: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
      log_tasks: Mutex::new(std::collections::HashMap::new()),
      log_seq: std::sync::atomic::AtomicU64::new(0),
      exec_sessions: Mutex::new(std::collections::HashMap::new()),
      exec_seq: std::sync::atomic::AtomicU64::new(0),
    })
    .invoke_handler(tauri::generate_handler![
      ping,
      docker::get_endpoint,
      docker::set_endpoint,
      docker::test_connection,
      docker::list_containers,
      docker::list_images,
      docker::remove_image,
      docker::prune_images,
      docker::pull_image,
      docker::search_images,
      docker::image_history,
      docker::tag_image,
      docker::run_container,
      docker::container_action,
      docker::remove_container,
      docker::inspect_container,
      docker::stream_logs,
      docker::stop_logs,
      docker::save_text_file,
      docker::start_terminal,
      docker::terminal_write,
      docker::resize_terminal,
      docker::terminal_close,
      docker::watch_events,
      docker::watch_stats,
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
