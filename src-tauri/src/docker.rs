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
    InspectContainerOptions, KillContainerOptions, ListContainersOptions, LogOutput, LogsOptions,
    MemoryStatsStats, RemoveContainerOptions, StartContainerOptions, Stats, StatsOptions,
};
use bollard::exec::{CreateExecOptions, ResizeExecOptions, StartExecResults};
use bollard::models::PortTypeEnum;
use bollard::system::EventsOptions;
use bollard::Docker;
use futures_util::StreamExt;
use serde::Serialize;
use std::collections::HashMap;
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
