//! Docker connectivity layer.
//!
//! Resolves the Docker Engine API endpoint depending on the environment and
//! exposes container-management commands to the frontend. The rest of the app
//! never needs to know *where* the daemon lives — only this module does.
//!
//! Endpoint resolution (Fase 1):
//! - explicit `DOCKER_HOST` env var wins;
//! - Windows  -> TCP `tcp://localhost:2375` (Docker inside WSL, no TLS in MVP);
//! - Linux    -> rootless socket `$XDG_RUNTIME_DIR/docker.sock` if present,
//!               otherwise `/var/run/docker.sock`.

use bollard::container::{
    KillContainerOptions, ListContainersOptions, RemoveContainerOptions, StartContainerOptions,
};
use bollard::models::PortTypeEnum;
use bollard::system::EventsOptions;
use bollard::Docker;
use futures_util::StreamExt;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::Emitter;

/// App-wide state holding the currently selected Docker endpoint.
pub struct AppState {
    pub endpoint: Mutex<String>,
    /// Bumped every time a new events watcher starts, so stale watchers (e.g. from
    /// a previous endpoint) can notice they were superseded and stop.
    pub generation: Arc<AtomicU64>,
}

/// Best-effort default endpoint for the current platform.
pub fn default_endpoint() -> String {
    if let Ok(host) = std::env::var("DOCKER_HOST") {
        if !host.is_empty() {
            return host;
        }
    }

    #[cfg(windows)]
    {
        "tcp://localhost:2375".to_string()
    }

    #[cfg(unix)]
    {
        if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
            let sock = format!("{runtime}/docker.sock");
            if std::path::Path::new(&sock).exists() {
                return format!("unix://{sock}");
            }
        }
        "unix:///var/run/docker.sock".to_string()
    }
}

/// Connect to the daemon at `endpoint`, choosing the transport from its scheme.
async fn connect(endpoint: &str) -> Result<Docker, String> {
    let docker = if let Some(path) = endpoint.strip_prefix("unix://") {
        #[cfg(unix)]
        {
            Docker::connect_with_unix(path, 120, bollard::API_DEFAULT_VERSION)
                .map_err(|e| e.to_string())?
        }
        #[cfg(not(unix))]
        {
            let _ = path;
            return Err("Unix sockets are not supported on this platform; use tcp:// instead".into());
        }
    } else if endpoint.starts_with("tcp://") || endpoint.starts_with("http://") {
        Docker::connect_with_http(endpoint, 120, bollard::API_DEFAULT_VERSION)
            .map_err(|e| e.to_string())?
    } else {
        return Err(format!("Unsupported Docker endpoint: {endpoint}"));
    };
    Ok(docker)
}

/// Read the current endpoint out of state without holding the lock across await.
fn current_endpoint(state: &AppState) -> String {
    state.endpoint.lock().unwrap().clone()
}

fn port_type(t: Option<PortTypeEnum>) -> &'static str {
    match t {
        Some(PortTypeEnum::UDP) => "udp",
        Some(PortTypeEnum::SCTP) => "sctp",
        _ => "tcp",
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineInfo {
    pub endpoint: String,
    pub version: String,
    pub api_version: String,
    pub os: String,
    pub arch: String,
    pub kernel_version: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerInfo {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub ports: Vec<String>,
    pub created: i64,
}

#[tauri::command]
pub async fn get_endpoint(state: tauri::State<'_, AppState>) -> Result<String, String> {
    Ok(current_endpoint(&state))
}

#[tauri::command]
pub async fn set_endpoint(
    endpoint: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    *state.endpoint.lock().unwrap() = endpoint;
    Ok(())
}

/// Connect and return engine version info — used by the connection-test screen.
#[tauri::command]
pub async fn test_connection(state: tauri::State<'_, AppState>) -> Result<EngineInfo, String> {
    let endpoint = current_endpoint(&state);
    let docker = connect(&endpoint).await?;
    let v = docker.version().await.map_err(|e| e.to_string())?;
    Ok(EngineInfo {
        endpoint,
        version: v.version.unwrap_or_default(),
        api_version: v.api_version.unwrap_or_default(),
        os: v.os.unwrap_or_default(),
        arch: v.arch.unwrap_or_default(),
        kernel_version: v.kernel_version.unwrap_or_default(),
    })
}

/// List all containers (running and stopped).
#[tauri::command]
pub async fn list_containers(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<ContainerInfo>, String> {
    let endpoint = current_endpoint(&state);
    let docker = connect(&endpoint).await?;

    let options = ListContainersOptions::<String> {
        all: true,
        ..Default::default()
    };
    let containers = docker
        .list_containers(Some(options))
        .await
        .map_err(|e| e.to_string())?;

    let out = containers
        .into_iter()
        .map(|c| {
            let name = c
                .names
                .as_ref()
                .and_then(|n| n.first())
                .map(|n| n.trim_start_matches('/').to_string())
                .unwrap_or_default();

            let ports = c
                .ports
                .unwrap_or_default()
                .into_iter()
                .map(|p| match p.public_port {
                    Some(public) => format!(
                        "{}:{}->{}/{}",
                        p.ip.unwrap_or_default(),
                        public,
                        p.private_port,
                        port_type(p.typ)
                    ),
                    None => format!("{}/{}", p.private_port, port_type(p.typ)),
                })
                .collect();

            ContainerInfo {
                id: c.id.unwrap_or_default(),
                name,
                image: c.image.unwrap_or_default(),
                state: c.state.unwrap_or_default(),
                status: c.status.unwrap_or_default(),
                ports,
                created: c.created.unwrap_or_default(),
            }
        })
        .collect();

    Ok(out)
}

/// Non-destructive lifecycle actions on a container. Destructive removal lives in
/// `remove_container` (which takes an explicit `force` flag).
#[tauri::command]
pub async fn container_action(
    id: String,
    action: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let endpoint = current_endpoint(&state);
    let docker = connect(&endpoint).await?;

    match action.as_str() {
        "start" => docker
            .start_container(&id, None::<StartContainerOptions<String>>)
            .await
            .map_err(|e| e.to_string())?,
        "stop" => docker.stop_container(&id, None).await.map_err(|e| e.to_string())?,
        "restart" => docker
            .restart_container(&id, None)
            .await
            .map_err(|e| e.to_string())?,
        "pause" => docker.pause_container(&id).await.map_err(|e| e.to_string())?,
        "unpause" => docker.unpause_container(&id).await.map_err(|e| e.to_string())?,
        "kill" => docker
            .kill_container(&id, None::<KillContainerOptions<String>>)
            .await
            .map_err(|e| e.to_string())?,
        other => return Err(format!("ação desconhecida: {other}")),
    }

    Ok(())
}

/// Remove a container. `force` kills it first if running (Docker `-f`).
#[tauri::command]
pub async fn remove_container(
    id: String,
    force: bool,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let endpoint = current_endpoint(&state);
    let docker = connect(&endpoint).await?;

    let options = RemoveContainerOptions {
        force,
        v: false,
        link: false,
    };
    docker
        .remove_container(&id, Some(options))
        .await
        .map_err(|e| e.to_string())?;

    Ok(())
}

/// A container lifecycle event forwarded to the frontend (`docker-event`).
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DockerEvent {
    pub action: String,
    pub id: String,
}

/// Subscribe to the daemon's container event stream and emit a `docker-event`
/// to the frontend for each one, so the UI can refresh reactively instead of
/// polling. Calling this again (e.g. after switching endpoints) supersedes the
/// previous watcher via the generation counter.
#[tauri::command]
pub async fn watch_events(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let endpoint = current_endpoint(&state);
    let docker = connect(&endpoint).await?;

    let generation = state.generation.clone();
    let my_gen = generation.fetch_add(1, Ordering::SeqCst) + 1;

    tauri::async_runtime::spawn(async move {
        let mut filters = HashMap::new();
        filters.insert("type".to_string(), vec!["container".to_string()]);
        let opts = EventsOptions::<String> {
            since: None,
            until: None,
            filters,
        };

        let mut stream = docker.events(Some(opts));
        while let Some(item) = stream.next().await {
            // A newer watcher took over — stop this one.
            if generation.load(Ordering::SeqCst) != my_gen {
                break;
            }
            if let Ok(ev) = item {
                let event = DockerEvent {
                    action: ev.action.unwrap_or_default(),
                    id: ev.actor.and_then(|a| a.id).unwrap_or_default(),
                };
                let _ = app.emit("docker-event", event);
            }
        }
    });

    Ok(())
}
