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
    Config, CreateContainerOptions, InspectContainerOptions, KillContainerOptions,
    ListContainersOptions, LogOutput, LogsOptions, MemoryStatsStats, RemoveContainerOptions,
    StartContainerOptions, Stats, StatsOptions,
};
use bollard::exec::{CreateExecOptions, ResizeExecOptions, StartExecResults};
use bollard::container::PruneContainersOptions;
use bollard::image::{
    CreateImageOptions, ListImagesOptions, PruneImagesOptions, RemoveImageOptions,
    SearchImagesOptions, TagImageOptions,
};
use bollard::network::PruneNetworksOptions;
use bollard::volume::PruneVolumesOptions;
use bollard::models::{
    EndpointSettings, HostConfig, PortBinding, PortTypeEnum, RestartPolicy, RestartPolicyNameEnum,
};
use bollard::network::{
    ConnectNetworkOptions, CreateNetworkOptions, DisconnectNetworkOptions, InspectNetworkOptions,
    ListNetworksOptions,
};
use bollard::system::EventsOptions;
use bollard::volume::{CreateVolumeOptions, ListVolumesOptions, RemoveVolumeOptions};
use bollard::Docker;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;
use tauri::Emitter;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

/// App-wide state holding the currently selected Docker endpoint.
pub struct AppState {
    pub endpoint: Mutex<String>,
    /// Bumped every time a new events watcher starts, so stale watchers (e.g. from
    /// a previous endpoint) can notice they were superseded and stop.
    pub generation: Arc<AtomicU64>,
    /// Same idea for the stats watchers, which restart whenever the running set
    /// changes.
    pub stats_gen: Arc<AtomicU64>,
    /// Supersedes the aggregated stack-log streams (one viewer at a time).
    pub stack_log_gen: Arc<AtomicU64>,
    /// Running log-stream tasks, keyed by session id, so they can be aborted.
    pub log_tasks: Mutex<HashMap<u64, tauri::async_runtime::JoinHandle<()>>>,
    /// Monotonic source of log-stream session ids.
    pub log_seq: AtomicU64,
    /// Live exec/terminal sessions, keyed by session id.
    pub exec_sessions: Mutex<HashMap<u64, ExecSession>>,
    /// Monotonic source of exec/terminal session ids.
    pub exec_seq: AtomicU64,
}

/// A live interactive exec: its stdin sender and the exec id (for resize).
pub struct ExecSession {
    pub stdin: UnboundedSender<Vec<u8>>,
    pub exec_id: String,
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageInfo {
    pub id: String,
    pub repo_tags: Vec<String>,
    pub size: i64,
    pub created: i64,
    pub containers: i64,
}

/// List local images (top-level, non-intermediate).
#[tauri::command]
pub async fn list_images(state: tauri::State<'_, AppState>) -> Result<Vec<ImageInfo>, String> {
    let docker = connect(&current_endpoint(&state)).await?;
    let opts = ListImagesOptions::<String> {
        all: false,
        ..Default::default()
    };
    let images = docker.list_images(Some(opts)).await.map_err(|e| e.to_string())?;

    Ok(images
        .into_iter()
        .map(|i| ImageInfo {
            id: i.id,
            repo_tags: i.repo_tags,
            size: i.size,
            created: i.created,
            containers: i.containers,
        })
        .collect())
}

/// Remove an image. `force` removes it even if tagged/in use by stopped containers.
#[tauri::command]
pub async fn remove_image(
    id: String,
    force: bool,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let docker = connect(&current_endpoint(&state)).await?;
    docker
        .remove_image(&id, Some(RemoveImageOptions { force, noprune: false }), None)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PruneResult {
    pub deleted: u64,
    pub space_reclaimed: i64,
}

/// Prune unused images. When `dangling_only` is false, removes all unused images
/// (Docker's `-a`), not just dangling ones.
#[tauri::command]
pub async fn prune_images(
    dangling_only: bool,
    state: tauri::State<'_, AppState>,
) -> Result<PruneResult, String> {
    let docker = connect(&current_endpoint(&state)).await?;
    let mut filters = HashMap::new();
    if !dangling_only {
        filters.insert("dangling".to_string(), vec!["false".to_string()]);
    }
    let res = docker
        .prune_images(Some(PruneImagesOptions { filters }))
        .await
        .map_err(|e| e.to_string())?;

    Ok(PruneResult {
        deleted: res.images_deleted.map(|v| v.len() as u64).unwrap_or(0),
        space_reclaimed: res.space_reclaimed.unwrap_or(0),
    })
}

/// One progress frame while pulling an image, forwarded over a Tauri channel.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PullProgress {
    pub status: String,
    pub id: String,
    pub progress: String,
}

/// Pull `image:tag` from its registry, streaming progress frames to `on_progress`.
#[tauri::command]
pub async fn pull_image(
    image: String,
    tag: String,
    on_progress: Channel<PullProgress>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let docker = connect(&current_endpoint(&state)).await?;
    let opts = CreateImageOptions {
        from_image: image,
        tag: if tag.is_empty() { "latest".to_string() } else { tag },
        ..Default::default()
    };

    let mut stream = docker.create_image(Some(opts), None, None);
    while let Some(item) = stream.next().await {
        match item {
            Ok(info) => {
                let _ = on_progress.send(PullProgress {
                    status: info.status.unwrap_or_default(),
                    id: info.id.unwrap_or_default(),
                    progress: info.progress.unwrap_or_default(),
                });
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageSearchResult {
    pub name: String,
    pub description: String,
    pub stars: i64,
    pub official: bool,
}

/// Search Docker Hub for images matching `term`.
#[tauri::command]
pub async fn search_images(
    term: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<ImageSearchResult>, String> {
    let docker = connect(&current_endpoint(&state)).await?;
    let opts = SearchImagesOptions {
        term,
        limit: Some(25),
        ..Default::default()
    };
    let results = docker.search_images(opts).await.map_err(|e| e.to_string())?;

    Ok(results
        .into_iter()
        .map(|r| ImageSearchResult {
            name: r.name.unwrap_or_default(),
            description: r.description.unwrap_or_default(),
            stars: r.star_count.unwrap_or(0),
            official: r.is_official.unwrap_or(false),
        })
        .collect())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryLayer {
    pub id: String,
    pub created: i64,
    pub created_by: String,
    pub size: i64,
    pub comment: String,
    pub tags: Vec<String>,
}

/// Image layer history (like `docker history`).
#[tauri::command]
pub async fn image_history(
    id: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<HistoryLayer>, String> {
    let docker = connect(&current_endpoint(&state)).await?;
    let hist = docker.image_history(&id).await.map_err(|e| e.to_string())?;

    Ok(hist
        .into_iter()
        .map(|h| HistoryLayer {
            id: h.id,
            created: h.created,
            created_by: h.created_by,
            size: h.size,
            comment: h.comment,
            tags: h.tags,
        })
        .collect())
}

/// Add a `repo:tag` to an existing image.
#[tauri::command]
pub async fn tag_image(
    id: String,
    repo: String,
    tag: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let docker = connect(&current_endpoint(&state)).await?;
    docker
        .tag_image(&id, Some(TagImageOptions { repo, tag }))
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortMapping {
    pub host: String,
    pub container: String,
    pub proto: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeMapping {
    pub host: String,
    pub container: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunConfig {
    pub image: String,
    pub name: Option<String>,
    pub ports: Vec<PortMapping>,
    pub env: Vec<String>,
    pub volumes: Vec<VolumeMapping>,
    pub network: Option<String>,
    pub restart_policy: String,
}

/// Create a container from an image with the given config and start it. Returns
/// the new container id.
#[tauri::command]
pub async fn run_container(
    config: RunConfig,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let docker = connect(&current_endpoint(&state)).await?;

    let mut exposed: HashMap<String, HashMap<(), ()>> = HashMap::new();
    let mut port_bindings: HashMap<String, Option<Vec<PortBinding>>> = HashMap::new();
    for p in &config.ports {
        let key = format!("{}/{}", p.container, p.proto);
        exposed.insert(key.clone(), HashMap::new());
        port_bindings.insert(
            key,
            Some(vec![PortBinding {
                host_ip: None,
                host_port: Some(p.host.clone()),
            }]),
        );
    }

    let binds: Vec<String> = config
        .volumes
        .iter()
        .map(|v| format!("{}:{}", v.host, v.container))
        .collect();

    let restart_name = match config.restart_policy.as_str() {
        "always" => RestartPolicyNameEnum::ALWAYS,
        "unless-stopped" => RestartPolicyNameEnum::UNLESS_STOPPED,
        "on-failure" => RestartPolicyNameEnum::ON_FAILURE,
        _ => RestartPolicyNameEnum::NO,
    };

    let host_config = HostConfig {
        port_bindings: (!port_bindings.is_empty()).then_some(port_bindings),
        binds: (!binds.is_empty()).then_some(binds),
        network_mode: config.network.filter(|n| !n.is_empty()),
        restart_policy: Some(RestartPolicy {
            name: Some(restart_name),
            maximum_retry_count: None,
        }),
        ..Default::default()
    };

    let container_config = Config {
        image: Some(config.image.clone()),
        env: (!config.env.is_empty()).then_some(config.env.clone()),
        exposed_ports: (!exposed.is_empty()).then_some(exposed),
        host_config: Some(host_config),
        ..Default::default()
    };

    let options = config
        .name
        .filter(|n| !n.is_empty())
        .map(|name| CreateContainerOptions {
            name,
            platform: None,
        });

    let created = docker
        .create_container(options, container_config)
        .await
        .map_err(|e| e.to_string())?;

    docker
        .start_container(&created.id, None::<StartContainerOptions<String>>)
        .await
        .map_err(|e| e.to_string())?;

    Ok(created.id)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeInfo {
    pub name: String,
    pub driver: String,
    pub mountpoint: String,
    pub created_at: String,
    pub scope: String,
}

/// List local volumes.
#[tauri::command]
pub async fn list_volumes(state: tauri::State<'_, AppState>) -> Result<Vec<VolumeInfo>, String> {
    let docker = connect(&current_endpoint(&state)).await?;
    let res = docker
        .list_volumes(None::<ListVolumesOptions<String>>)
        .await
        .map_err(|e| e.to_string())?;

    Ok(res
        .volumes
        .unwrap_or_default()
        .into_iter()
        .map(|v| VolumeInfo {
            name: v.name,
            driver: v.driver,
            mountpoint: v.mountpoint,
            created_at: v.created_at.unwrap_or_default(),
            scope: v.scope.map(|s| enum_str(&s)).unwrap_or_default(),
        })
        .collect())
}

/// Create a named volume (defaults to the `local` driver).
#[tauri::command]
pub async fn create_volume(
    name: String,
    driver: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let docker = connect(&current_endpoint(&state)).await?;
    docker
        .create_volume(CreateVolumeOptions {
            name,
            driver: if driver.is_empty() { "local".to_string() } else { driver },
            ..Default::default()
        })
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Remove a volume. `force` removes it even if referenced.
#[tauri::command]
pub async fn remove_volume(
    name: String,
    force: bool,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let docker = connect(&current_endpoint(&state)).await?;
    docker
        .remove_volume(&name, Some(RemoveVolumeOptions { force }))
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Prune unused volumes.
#[tauri::command]
pub async fn prune_volumes(state: tauri::State<'_, AppState>) -> Result<PruneResult, String> {
    let docker = connect(&current_endpoint(&state)).await?;
    let res = docker
        .prune_volumes(None::<bollard::volume::PruneVolumesOptions<String>>)
        .await
        .map_err(|e| e.to_string())?;

    Ok(PruneResult {
        deleted: res.volumes_deleted.map(|v| v.len() as u64).unwrap_or(0),
        space_reclaimed: res.space_reclaimed.unwrap_or(0),
    })
}

/// Names of containers currently using `volume`.
#[tauri::command]
pub async fn volume_containers(
    volume: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let docker = connect(&current_endpoint(&state)).await?;
    let mut filters = HashMap::new();
    filters.insert("volume".to_string(), vec![volume]);
    let opts = ListContainersOptions {
        all: true,
        filters,
        ..Default::default()
    };
    let containers = docker.list_containers(Some(opts)).await.map_err(|e| e.to_string())?;

    Ok(containers
        .into_iter()
        .filter_map(|c| {
            c.names
                .and_then(|n| n.into_iter().next())
                .map(|n| n.trim_start_matches('/').to_string())
        })
        .collect())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkListItem {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub scope: String,
    pub containers: Vec<String>,
}

/// List networks.
#[tauri::command]
pub async fn list_networks(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<NetworkListItem>, String> {
    let docker = connect(&current_endpoint(&state)).await?;
    let nets = docker
        .list_networks(None::<ListNetworksOptions<String>>)
        .await
        .map_err(|e| e.to_string())?;

    Ok(nets
        .into_iter()
        .map(|n| NetworkListItem {
            id: n.id.unwrap_or_default(),
            name: n.name.unwrap_or_default(),
            driver: n.driver.unwrap_or_default(),
            scope: n.scope.unwrap_or_default(),
            containers: n
                .containers
                .map(|c| c.into_values().filter_map(|m| m.name).collect())
                .unwrap_or_default(),
        })
        .collect())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkMember {
    pub name: String,
    pub ipv4: String,
    pub mac: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDetails {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub scope: String,
    pub internal: bool,
    pub subnet: String,
    pub gateway: String,
    pub containers: Vec<NetworkMember>,
}

/// Inspect a network: IPAM subnet/gateway and connected containers.
#[tauri::command]
pub async fn inspect_network(
    id: String,
    state: tauri::State<'_, AppState>,
) -> Result<NetworkDetails, String> {
    let docker = connect(&current_endpoint(&state)).await?;
    let n = docker
        .inspect_network(&id, None::<InspectNetworkOptions<String>>)
        .await
        .map_err(|e| e.to_string())?;

    let (subnet, gateway) = n
        .ipam
        .and_then(|i| i.config)
        .and_then(|cfgs| cfgs.into_iter().next())
        .map(|c| (c.subnet.unwrap_or_default(), c.gateway.unwrap_or_default()))
        .unwrap_or_default();

    let containers = n
        .containers
        .unwrap_or_default()
        .into_values()
        .map(|m| NetworkMember {
            name: m.name.unwrap_or_default(),
            ipv4: m.ipv4_address.unwrap_or_default(),
            mac: m.mac_address.unwrap_or_default(),
        })
        .collect();

    Ok(NetworkDetails {
        id: n.id.unwrap_or_default(),
        name: n.name.unwrap_or_default(),
        driver: n.driver.unwrap_or_default(),
        scope: n.scope.unwrap_or_default(),
        internal: n.internal.unwrap_or(false),
        subnet,
        gateway,
        containers,
    })
}

/// Create a network (defaults to the `bridge` driver).
#[tauri::command]
pub async fn create_network(
    name: String,
    driver: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let docker = connect(&current_endpoint(&state)).await?;
    docker
        .create_network(CreateNetworkOptions {
            name,
            driver: if driver.is_empty() { "bridge".to_string() } else { driver },
            ..Default::default()
        })
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Remove a network.
#[tauri::command]
pub async fn remove_network(
    id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let docker = connect(&current_endpoint(&state)).await?;
    docker.remove_network(&id).await.map_err(|e| e.to_string())?;
    Ok(())
}

/// Connect a container to a network.
#[tauri::command]
pub async fn connect_network(
    network: String,
    container: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let docker = connect(&current_endpoint(&state)).await?;
    docker
        .connect_network(
            &network,
            ConnectNetworkOptions {
                container,
                endpoint_config: EndpointSettings::default(),
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Disconnect a container from a network.
#[tauri::command]
pub async fn disconnect_network(
    network: String,
    container: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let docker = connect(&current_endpoint(&state)).await?;
    docker
        .disconnect_network(
            &network,
            DisconnectNetworkOptions {
                container,
                force: false,
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Prune unused networks.
#[tauri::command]
pub async fn prune_networks(state: tauri::State<'_, AppState>) -> Result<PruneResult, String> {
    let docker = connect(&current_endpoint(&state)).await?;
    let res = docker
        .prune_networks(None::<bollard::network::PruneNetworksOptions<String>>)
        .await
        .map_err(|e| e.to_string())?;

    Ok(PruneResult {
        deleted: res.networks_deleted.map(|v| v.len() as u64).unwrap_or(0),
        space_reclaimed: 0,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StackService {
    pub service: String,
    pub id: String,
    pub name: String,
    pub state: String,
    pub status: String,
    pub image: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StackInfo {
    pub project: String,
    pub working_dir: String,
    pub config_files: Vec<String>,
    pub services: Vec<StackService>,
}

/// Discover Compose stacks by grouping containers via the
/// `com.docker.compose.project` label.
#[tauri::command]
pub async fn list_stacks(state: tauri::State<'_, AppState>) -> Result<Vec<StackInfo>, String> {
    let docker = connect(&current_endpoint(&state)).await?;
    let opts = ListContainersOptions::<String> {
        all: true,
        ..Default::default()
    };
    let containers = docker.list_containers(Some(opts)).await.map_err(|e| e.to_string())?;

    let mut map: HashMap<String, StackInfo> = HashMap::new();
    for c in containers {
        let labels = c.labels.unwrap_or_default();
        let project = match labels.get("com.docker.compose.project") {
            Some(p) => p.clone(),
            None => continue,
        };

        let entry = map.entry(project.clone()).or_insert_with(|| StackInfo {
            project: project.clone(),
            working_dir: labels
                .get("com.docker.compose.project.working_dir")
                .cloned()
                .unwrap_or_default(),
            config_files: labels
                .get("com.docker.compose.project.config_files")
                .map(|s| s.split(',').map(|x| x.trim().to_string()).collect())
                .unwrap_or_default(),
            services: vec![],
        });

        let name = c
            .names
            .as_ref()
            .and_then(|n| n.first())
            .map(|n| n.trim_start_matches('/').to_string())
            .unwrap_or_default();

        entry.services.push(StackService {
            service: labels.get("com.docker.compose.service").cloned().unwrap_or_default(),
            id: c.id.unwrap_or_default(),
            name,
            state: c.state.unwrap_or_default(),
            status: c.status.unwrap_or_default(),
            image: c.image.unwrap_or_default(),
        });
    }

    let mut stacks: Vec<StackInfo> = map.into_values().collect();
    stacks.sort_by(|a, b| a.project.cmp(&b.project));
    for s in &mut stacks {
        s.services.sort_by(|a, b| a.service.cmp(&b.service));
    }
    Ok(stacks)
}

/// Start / stop / restart every container of a Compose project (bollard — no CLI).
#[tauri::command]
pub async fn stack_lifecycle(
    project: String,
    action: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let docker = connect(&current_endpoint(&state)).await?;
    let mut filters = HashMap::new();
    filters.insert(
        "label".to_string(),
        vec![format!("com.docker.compose.project={project}")],
    );
    let opts = ListContainersOptions {
        all: true,
        filters,
        ..Default::default()
    };
    let containers = docker.list_containers(Some(opts)).await.map_err(|e| e.to_string())?;

    for c in containers {
        let Some(id) = c.id else { continue };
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
            other => return Err(format!("ação desconhecida: {other}")),
        }
    }
    Ok(())
}

/// Run `docker compose <action>` for a project, pointing the CLI at the current
/// endpoint via `DOCKER_HOST`. Requires the Docker CLI (with the compose plugin).
fn run_compose(
    endpoint: &str,
    project: &str,
    working_dir: &str,
    config_files: &[String],
    action: &[&str],
) -> Result<String, String> {
    let mut cmd = Command::new("docker");
    cmd.arg("compose").arg("-p").arg(project);
    for f in config_files {
        if !f.is_empty() {
            cmd.arg("-f").arg(f);
        }
    }
    cmd.args(action);
    if !working_dir.is_empty() {
        cmd.current_dir(working_dir);
    }
    cmd.env("DOCKER_HOST", endpoint);

    let out = cmd.output().map_err(|e| {
        format!("não foi possível executar `docker compose` (a CLI do Docker está instalada e no PATH?): {e}")
    })?;

    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("docker compose falhou (exit {:?})", out.status.code())
        } else {
            err
        })
    }
}

/// `docker compose up -d` for a stack (recreates from the compose file).
#[tauri::command]
pub async fn compose_up(
    project: String,
    working_dir: String,
    config_files: Vec<String>,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let endpoint = current_endpoint(&state);
    tauri::async_runtime::spawn_blocking(move || {
        run_compose(&endpoint, &project, &working_dir, &config_files, &["up", "-d"])
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Stream aggregated logs for every container of one or more Compose projects,
/// prefixing each line with its service (and project, when more than one — used by
/// groups). Superseded by the next call (or `stop_stack_logs`).
#[tauri::command]
pub async fn stream_stack_logs(
    projects: Vec<String>,
    on_log: Channel<LogChunk>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let generation = state.stack_log_gen.clone();
    let my_gen = generation.fetch_add(1, Ordering::SeqCst) + 1;
    let endpoint = current_endpoint(&state);
    let multi = projects.len() > 1;

    let lister = connect(&endpoint).await?;
    for project in projects {
        let mut filters = HashMap::new();
        filters.insert(
            "label".to_string(),
            vec![format!("com.docker.compose.project={project}")],
        );
        let opts = ListContainersOptions {
            all: true,
            filters,
            ..Default::default()
        };
        let containers = lister.list_containers(Some(opts)).await.map_err(|e| e.to_string())?;

        for c in containers {
            let Some(id) = c.id else { continue };
            let service = c
                .labels
                .and_then(|l| l.get("com.docker.compose.service").cloned())
                .unwrap_or_default();
            let prefix = if multi {
                format!("{project}/{service}")
            } else {
                service
            };
            let docker = connect(&endpoint).await?;
            let on_log = on_log.clone();
            let generation = generation.clone();

            tauri::async_runtime::spawn(async move {
                let opts = LogsOptions::<String> {
                    follow: true,
                    stdout: true,
                    stderr: true,
                    timestamps: false,
                    tail: "100".to_string(),
                    ..Default::default()
                };
                let mut stream = docker.logs(&id, Some(opts));
                while let Some(item) = stream.next().await {
                    if generation.load(Ordering::SeqCst) != my_gen {
                        break;
                    }
                    let Ok(out) = item else { break };
                    let (stream_name, bytes) = match out {
                        LogOutput::StdErr { message } => ("stderr", message),
                        LogOutput::StdOut { message } => ("stdout", message),
                        LogOutput::Console { message } => ("stdout", message),
                        LogOutput::StdIn { message } => ("stdin", message),
                    };
                    let line = String::from_utf8_lossy(&bytes);
                    let chunk = LogChunk {
                        stream: stream_name.to_string(),
                        text: format!("{prefix} | {}", line.trim_end_matches('\n')),
                    };
                    if on_log.send(chunk).is_err() {
                        break;
                    }
                }
            });
        }
    }

    Ok(())
}

/// Stop the aggregated stack-log streams.
#[tauri::command]
pub async fn stop_stack_logs(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.stack_log_gen.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

/// `docker compose down` for a stack.
#[tauri::command]
pub async fn compose_down(
    project: String,
    working_dir: String,
    config_files: Vec<String>,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let endpoint = current_endpoint(&state);
    tauri::async_runtime::spawn_blocking(move || {
        run_compose(&endpoint, &project, &working_dir, &config_files, &["down"])
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickedCompose {
    pub config_file: String,
    pub working_dir: String,
}

/// Native picker for a compose file. Returns its path and parent directory, so a
/// project can be added to a group even before it has any containers.
#[tauri::command]
pub async fn pick_compose_file() -> Result<Option<PickedCompose>, String> {
    let path = tauri::async_runtime::spawn_blocking(|| {
        rfd::FileDialog::new()
            .add_filter("Compose", &["yml", "yaml"])
            .set_title("Selecione o docker-compose.yml")
            .pick_file()
    })
    .await
    .map_err(|e| e.to_string())?;

    Ok(path.map(|p| PickedCompose {
        working_dir: p
            .parent()
            .map(|d| d.to_string_lossy().to_string())
            .unwrap_or_default(),
        config_file: p.to_string_lossy().to_string(),
    }))
}

/// Resolve the Compose project name for a compose file via `docker compose config`
/// (honors a top-level `name:` or falls back to the directory name).
#[tauri::command]
pub async fn compose_project_name(
    working_dir: String,
    config_files: Vec<String>,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let endpoint = current_endpoint(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = Command::new("docker");
        cmd.arg("compose");
        for f in &config_files {
            if !f.is_empty() {
                cmd.arg("-f").arg(f);
            }
        }
        cmd.arg("config").arg("--format").arg("json");
        if !working_dir.is_empty() {
            cmd.current_dir(&working_dir);
        }
        cmd.env("DOCKER_HOST", &endpoint);

        let out = cmd.output().map_err(|e| {
            format!("não foi possível executar `docker compose config` (a CLI do Docker está no PATH?): {e}")
        })?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        let v: serde_json::Value =
            serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
        v.get("name")
            .and_then(|n| n.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| "não foi possível resolver o nome do projeto".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskUsage {
    pub images_size: i64,
    pub images_count: u64,
    pub containers_size: i64,
    pub containers_count: u64,
    pub volumes_size: i64,
    pub volumes_count: u64,
    pub build_cache_size: i64,
}

/// Disk usage summary (like `docker system df`).
#[tauri::command]
pub async fn system_df(state: tauri::State<'_, AppState>) -> Result<DiskUsage, String> {
    let docker = connect(&current_endpoint(&state)).await?;
    let df = docker.df().await.map_err(|e| e.to_string())?;

    let images = df.images.unwrap_or_default();
    let containers = df.containers.unwrap_or_default();
    let volumes = df.volumes.unwrap_or_default();
    let build_cache = df.build_cache.unwrap_or_default();

    Ok(DiskUsage {
        images_size: df.layers_size.unwrap_or(0),
        images_count: images.len() as u64,
        containers_size: containers.iter().map(|c| c.size_rw.unwrap_or(0)).sum(),
        containers_count: containers.len() as u64,
        volumes_size: volumes
            .iter()
            .filter_map(|v| v.usage_data.as_ref().map(|u| u.size))
            .sum(),
        volumes_count: volumes.len() as u64,
        build_cache_size: build_cache.iter().map(|b| b.size.unwrap_or(0)).sum(),
    })
}

/// Global prune: stopped containers, unused images, unused networks, and
/// optionally unused volumes. Returns the aggregate reclaimed space.
#[tauri::command]
pub async fn prune_system(
    volumes: bool,
    state: tauri::State<'_, AppState>,
) -> Result<PruneResult, String> {
    let docker = connect(&current_endpoint(&state)).await?;
    let mut reclaimed = 0i64;
    let mut deleted = 0u64;

    let c = docker
        .prune_containers(None::<PruneContainersOptions<String>>)
        .await
        .map_err(|e| e.to_string())?;
    reclaimed += c.space_reclaimed.unwrap_or(0);
    deleted += c.containers_deleted.map(|v| v.len() as u64).unwrap_or(0);

    let mut filters = HashMap::new();
    filters.insert("dangling".to_string(), vec!["false".to_string()]);
    let img = docker
        .prune_images(Some(PruneImagesOptions { filters }))
        .await
        .map_err(|e| e.to_string())?;
    reclaimed += img.space_reclaimed.unwrap_or(0);
    deleted += img.images_deleted.map(|v| v.len() as u64).unwrap_or(0);

    let net = docker
        .prune_networks(None::<PruneNetworksOptions<String>>)
        .await
        .map_err(|e| e.to_string())?;
    deleted += net.networks_deleted.map(|v| v.len() as u64).unwrap_or(0);

    if volumes {
        let vol = docker
            .prune_volumes(None::<PruneVolumesOptions<String>>)
            .await
            .map_err(|e| e.to_string())?;
        reclaimed += vol.space_reclaimed.unwrap_or(0);
        deleted += vol.volumes_deleted.map(|v| v.len() as u64).unwrap_or(0);
    }

    Ok(PruneResult {
        deleted,
        space_reclaimed: reclaimed,
    })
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

/// Serialize a bollard model enum to its wire string (e.g. `RUNNING` -> "running").
fn enum_str<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|x| x.as_str().map(String::from))
        .unwrap_or_default()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyVal {
    pub key: String,
    pub value: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MountInfo {
    pub typ: String,
    pub source: String,
    pub destination: String,
    pub rw: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkInfo {
    pub name: String,
    pub ip_address: String,
    pub gateway: String,
    pub mac_address: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerDetails {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub created: String,
    pub command: String,
    pub restart_policy: String,
    pub ports: Vec<String>,
    pub env: Vec<String>,
    pub mounts: Vec<MountInfo>,
    pub networks: Vec<NetworkInfo>,
    pub labels: Vec<KeyVal>,
}

/// Full `inspect` of a container, curated into a UI-friendly shape.
#[tauri::command]
pub async fn inspect_container(
    id: String,
    state: tauri::State<'_, AppState>,
) -> Result<ContainerDetails, String> {
    let endpoint = current_endpoint(&state);
    let docker = connect(&endpoint).await?;

    let c = docker
        .inspect_container(&id, None::<InspectContainerOptions>)
        .await
        .map_err(|e| e.to_string())?;

    let config = c.config.unwrap_or_default();
    let host_config = c.host_config.unwrap_or_default();
    let net = c.network_settings.unwrap_or_default();

    let command = config
        .cmd
        .as_ref()
        .map(|cmd| cmd.join(" "))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| c.path.clone().unwrap_or_default());

    let restart_policy = host_config
        .restart_policy
        .and_then(|p| p.name)
        .map(|n| enum_str(&n))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "no".to_string());

    // Published/exposed ports from network settings.
    let mut ports: Vec<String> = net
        .ports
        .unwrap_or_default()
        .into_iter()
        .flat_map(|(port, bindings)| match bindings {
            Some(bs) if !bs.is_empty() => bs
                .into_iter()
                .map(|b| {
                    format!(
                        "{}:{}->{}",
                        b.host_ip.unwrap_or_default(),
                        b.host_port.unwrap_or_default(),
                        port
                    )
                })
                .collect::<Vec<_>>(),
            _ => vec![port],
        })
        .collect();
    ports.sort();

    let mounts = c
        .mounts
        .unwrap_or_default()
        .into_iter()
        .map(|m| MountInfo {
            typ: m.typ.map(|t| enum_str(&t)).unwrap_or_default(),
            source: m.source.unwrap_or_default(),
            destination: m.destination.unwrap_or_default(),
            rw: m.rw.unwrap_or(false),
        })
        .collect();

    let mut networks: Vec<NetworkInfo> = net
        .networks
        .unwrap_or_default()
        .into_iter()
        .map(|(name, e)| NetworkInfo {
            name,
            ip_address: e.ip_address.unwrap_or_default(),
            gateway: e.gateway.unwrap_or_default(),
            mac_address: e.mac_address.unwrap_or_default(),
        })
        .collect();
    networks.sort_by(|a, b| a.name.cmp(&b.name));

    let mut labels: Vec<KeyVal> = config
        .labels
        .unwrap_or_default()
        .into_iter()
        .map(|(key, value)| KeyVal { key, value })
        .collect();
    labels.sort_by(|a, b| a.key.cmp(&b.key));

    Ok(ContainerDetails {
        id: c.id.unwrap_or_default(),
        name: c.name.unwrap_or_default().trim_start_matches('/').to_string(),
        image: config.image.unwrap_or_default(),
        state: c.state.and_then(|s| s.status).map(|s| enum_str(&s)).unwrap_or_default(),
        created: c.created.unwrap_or_default(),
        command,
        restart_policy,
        ports,
        env: config.env.unwrap_or_default(),
        mounts,
        networks,
        labels,
    })
}

/// One chunk of container log output, forwarded over a Tauri channel.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LogChunk {
    pub stream: String,
    pub text: String,
}

/// Stream a container's logs to the frontend via `on_log`. Returns a session id
/// that `stop_logs` can use to abort the stream (e.g. when the panel closes or
/// options change and the stream must be restarted).
#[tauri::command]
pub async fn stream_logs(
    id: String,
    tail: String,
    timestamps: bool,
    follow: bool,
    on_log: Channel<LogChunk>,
    state: tauri::State<'_, AppState>,
) -> Result<u64, String> {
    let endpoint = current_endpoint(&state);
    let docker = connect(&endpoint).await?;

    let session = state.log_seq.fetch_add(1, Ordering::SeqCst) + 1;

    let handle = tauri::async_runtime::spawn(async move {
        let opts = LogsOptions::<String> {
            follow,
            stdout: true,
            stderr: true,
            timestamps,
            tail,
            ..Default::default()
        };

        let mut stream = docker.logs(&id, Some(opts));
        while let Some(item) = stream.next().await {
            let Ok(out) = item else { break };
            let (stream_name, bytes) = match out {
                LogOutput::StdErr { message } => ("stderr", message),
                LogOutput::StdOut { message } => ("stdout", message),
                LogOutput::Console { message } => ("stdout", message),
                LogOutput::StdIn { message } => ("stdin", message),
            };
            let chunk = LogChunk {
                stream: stream_name.to_string(),
                text: String::from_utf8_lossy(&bytes).to_string(),
            };
            if on_log.send(chunk).is_err() {
                break;
            }
        }
    });

    state.log_tasks.lock().unwrap().insert(session, handle);
    Ok(session)
}

/// Abort a running log stream started by `stream_logs`.
#[tauri::command]
pub async fn stop_logs(session: u64, state: tauri::State<'_, AppState>) -> Result<(), String> {
    if let Some(handle) = state.log_tasks.lock().unwrap().remove(&session) {
        handle.abort();
    }
    Ok(())
}

/// Prompt for a path with a native dialog and write `contents` there. Returns the
/// chosen path, or `None` if the user cancelled.
#[tauri::command]
pub async fn save_text_file(
    default_name: String,
    contents: String,
) -> Result<Option<String>, String> {
    let path = tauri::async_runtime::spawn_blocking(move || {
        rfd::FileDialog::new().set_file_name(&default_name).save_file()
    })
    .await
    .map_err(|e| e.to_string())?;

    match path {
        Some(p) => {
            std::fs::write(&p, contents).map_err(|e| e.to_string())?;
            Ok(Some(p.to_string_lossy().to_string()))
        }
        None => Ok(None),
    }
}

/// Open an interactive exec (TTY) inside a container. Output bytes are pushed to
/// `on_output`; stdin arrives via `terminal_write`. Returns a session id used by
/// `terminal_write` / `terminal_close`.
#[tauri::command]
pub async fn start_terminal(
    id: String,
    cmd: Vec<String>,
    on_output: Channel<Vec<u8>>,
    state: tauri::State<'_, AppState>,
) -> Result<u64, String> {
    let endpoint = current_endpoint(&state);
    let docker = connect(&endpoint).await?;

    let exec = docker
        .create_exec(
            &id,
            CreateExecOptions {
                attach_stdin: Some(true),
                attach_stdout: Some(true),
                attach_stderr: Some(true),
                tty: Some(true),
                cmd: Some(cmd),
                ..Default::default()
            },
        )
        .await
        .map_err(|e| e.to_string())?;

    let started = docker
        .start_exec(&exec.id, None)
        .await
        .map_err(|e| e.to_string())?;

    let session = state.exec_seq.fetch_add(1, Ordering::SeqCst) + 1;

    match started {
        StartExecResults::Attached { mut output, mut input } => {
            let (tx, mut rx) = unbounded_channel::<Vec<u8>>();
            state.exec_sessions.lock().unwrap().insert(
                session,
                ExecSession {
                    stdin: tx,
                    exec_id: exec.id.clone(),
                },
            );

            // stdin: forward bytes from `terminal_write` into the exec. Dropping the
            // sender (terminal_close) ends this loop and closes stdin.
            tauri::async_runtime::spawn(async move {
                while let Some(bytes) = rx.recv().await {
                    if input.write_all(&bytes).await.is_err() {
                        break;
                    }
                    let _ = input.flush().await;
                }
            });

            // stdout/stderr: push raw bytes to the frontend terminal.
            tauri::async_runtime::spawn(async move {
                while let Some(item) = output.next().await {
                    let Ok(out) = item else { break };
                    if on_output.send(out.into_bytes().to_vec()).is_err() {
                        break;
                    }
                }
            });
        }
        StartExecResults::Detached => {
            return Err("exec started detached (esperava TTY anexado)".into());
        }
    }

    Ok(session)
}

/// Write stdin bytes to a running terminal session.
#[tauri::command]
pub async fn terminal_write(
    session: u64,
    data: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    if let Some(sess) = state.exec_sessions.lock().unwrap().get(&session) {
        sess.stdin.send(data.into_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Resize the TTY of a running terminal session so full-screen apps (vim, htop,
/// less) render correctly.
#[tauri::command]
pub async fn resize_terminal(
    session: u64,
    rows: u16,
    cols: u16,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let exec_id = match state.exec_sessions.lock().unwrap().get(&session) {
        Some(sess) => sess.exec_id.clone(),
        None => return Ok(()),
    };

    let endpoint = current_endpoint(&state);
    let docker = connect(&endpoint).await?;
    docker
        .resize_exec(
            &exec_id,
            ResizeExecOptions {
                height: rows,
                width: cols,
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Close a terminal session: dropping the stdin sender ends the writer task and
/// closes the exec, which in turn ends the output stream.
#[tauri::command]
pub async fn terminal_close(session: u64, state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.exec_sessions.lock().unwrap().remove(&session);
    Ok(())
}

/// One resource-usage sample for a container, forwarded as `stats-event`.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct StatSample {
    pub id: String,
    pub cpu_pct: f64,
    pub mem_usage: u64,
    pub mem_limit: u64,
    pub mem_pct: f64,
    pub net_rx: u64,
    pub net_tx: u64,
    pub blk_read: u64,
    pub blk_write: u64,
}

/// CPU usage percent, computed from the deltas Docker includes in a streamed
/// stats frame (current vs. `precpu`), scaled by the number of CPUs.
fn cpu_percent(s: &Stats) -> f64 {
    let cpu_delta =
        s.cpu_stats.cpu_usage.total_usage as f64 - s.precpu_stats.cpu_usage.total_usage as f64;
    let system_delta = s.cpu_stats.system_cpu_usage.unwrap_or(0) as f64
        - s.precpu_stats.system_cpu_usage.unwrap_or(0) as f64;
    let cpus = s
        .cpu_stats
        .online_cpus
        .or_else(|| s.cpu_stats.cpu_usage.percpu_usage.as_ref().map(|v| v.len() as u64))
        .unwrap_or(1)
        .max(1) as f64;

    if system_delta > 0.0 && cpu_delta > 0.0 {
        (cpu_delta / system_delta) * cpus * 100.0
    } else {
        0.0
    }
}

/// Memory used (usage minus inactive file cache, like Docker Desktop) and limit.
fn mem_used_limit(s: &Stats) -> (u64, u64) {
    let usage = s.memory_stats.usage.unwrap_or(0);
    let inactive = match &s.memory_stats.stats {
        Some(MemoryStatsStats::V1(v1)) => v1.inactive_file,
        Some(MemoryStatsStats::V2(v2)) => v2.inactive_file,
        None => 0,
    };
    (usage.saturating_sub(inactive), s.memory_stats.limit.unwrap_or(0))
}

/// Cumulative rx/tx bytes summed across all interfaces.
fn net_totals(s: &Stats) -> (u64, u64) {
    s.networks
        .as_ref()
        .map(|nets| {
            nets.values()
                .fold((0u64, 0u64), |(rx, tx), n| (rx + n.rx_bytes, tx + n.tx_bytes))
        })
        .unwrap_or((0, 0))
}

/// Cumulative block-IO read/write bytes.
fn blk_totals(s: &Stats) -> (u64, u64) {
    let (mut read, mut write) = (0u64, 0u64);
    if let Some(entries) = &s.blkio_stats.io_service_bytes_recursive {
        for e in entries {
            match e.op.to_lowercase().as_str() {
                "read" => read += e.value,
                "write" => write += e.value,
                _ => {}
            }
        }
    }
    (read, write)
}

/// Stream live resource stats for each id in `ids`, emitting `stats-event` per
/// sample. Re-invoking (e.g. when the running set changes) supersedes the previous
/// batch of stats streams via `stats_gen`.
#[tauri::command]
pub async fn watch_stats(
    ids: Vec<String>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let endpoint = current_endpoint(&state);
    let generation = state.stats_gen.clone();
    let my_gen = generation.fetch_add(1, Ordering::SeqCst) + 1;

    for id in ids {
        let docker = connect(&endpoint).await?;
        let app = app.clone();
        let generation = generation.clone();

        tauri::async_runtime::spawn(async move {
            let opts = StatsOptions {
                stream: true,
                one_shot: false,
            };
            let mut stream = docker.stats(&id, Some(opts));

            while let Some(item) = stream.next().await {
                if generation.load(Ordering::SeqCst) != my_gen {
                    break;
                }
                let Ok(s) = item else { break };

                let (mem_usage, mem_limit) = mem_used_limit(&s);
                let mem_pct = if mem_limit > 0 {
                    mem_usage as f64 / mem_limit as f64 * 100.0
                } else {
                    0.0
                };
                let (net_rx, net_tx) = net_totals(&s);
                let (blk_read, blk_write) = blk_totals(&s);

                let sample = StatSample {
                    id: id.clone(),
                    cpu_pct: cpu_percent(&s),
                    mem_usage,
                    mem_limit,
                    mem_pct,
                    net_rx,
                    net_tx,
                    blk_read,
                    blk_write,
                };
                let _ = app.emit("stats-event", sample);
            }
        });
    }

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
