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

use bollard::container::ListContainersOptions;
use bollard::models::PortTypeEnum;
use bollard::Docker;
use serde::Serialize;
use std::sync::Mutex;

/// App-wide state holding the currently selected Docker endpoint.
pub struct AppState {
    pub endpoint: Mutex<String>,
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
