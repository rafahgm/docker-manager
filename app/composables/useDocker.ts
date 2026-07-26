import { Channel, invoke } from '@tauri-apps/api/core'

export interface EngineInfo {
  endpoint: string
  version: string
  apiVersion: string
  os: string
  arch: string
  kernelVersion: string
}

export type ContainerAction = 'start' | 'stop' | 'restart' | 'pause' | 'unpause' | 'kill'

export interface ImageInfo {
  id: string
  repoTags: string[]
  size: number
  created: number
  containers: number
}

export interface PruneResult {
  deleted: number
  spaceReclaimed: number
}

export interface DiskUsage {
  imagesSize: number
  imagesCount: number
  containersSize: number
  containersCount: number
  volumesSize: number
  volumesCount: number
  buildCacheSize: number
}

export interface PullProgress {
  status: string
  id: string
  progress: string
}

export interface ImageSearchResult {
  name: string
  description: string
  stars: number
  official: boolean
}

export interface HistoryLayer {
  id: string
  created: number
  createdBy: string
  size: number
  comment: string
  tags: string[]
}

export interface VolumeInfo {
  name: string
  driver: string
  mountpoint: string
  createdAt: string
  scope: string
}

export interface StackService {
  service: string
  id: string
  name: string
  state: string
  status: string
  image: string
}

export interface StackInfo {
  project: string
  workingDir: string
  configFiles: string[]
  services: StackService[]
}

export interface PickedCompose {
  configFile: string
  workingDir: string
}

export interface NetworkListItem {
  id: string
  name: string
  driver: string
  scope: string
  containers: string[]
}

export interface NetworkMember {
  name: string
  ipv4: string
  mac: string
}

export interface NetworkDetails {
  id: string
  name: string
  driver: string
  scope: string
  internal: boolean
  subnet: string
  gateway: string
  containers: NetworkMember[]
}

export interface PortMapping {
  host: string
  container: string
  proto: string
}

export interface VolumeMapping {
  host: string
  container: string
}

export interface RunConfig {
  image: string
  name: string | null
  ports: PortMapping[]
  env: string[]
  volumes: VolumeMapping[]
  network: string | null
  restartPolicy: string
}

export interface LogChunk {
  stream: 'stdout' | 'stderr' | 'stdin'
  text: string
}

export interface DockerEvent {
  action: string
  id: string
}

export interface StatSample {
  id: string
  cpuPct: number
  memUsage: number
  memLimit: number
  memPct: number
  netRx: number
  netTx: number
  blkRead: number
  blkWrite: number
}

export interface KeyVal {
  key: string
  value: string
}

export interface MountInfo {
  typ: string
  source: string
  destination: string
  rw: boolean
}

export interface NetworkInfo {
  name: string
  ipAddress: string
  gateway: string
  macAddress: string
}

export interface ContainerDetails {
  id: string
  name: string
  image: string
  state: string
  created: string
  command: string
  restartPolicy: string
  ports: string[]
  env: string[]
  mounts: MountInfo[]
  networks: NetworkInfo[]
  labels: KeyVal[]
}

export interface ContainerInfo {
  id: string
  name: string
  image: string
  state: string
  status: string
  ports: string[]
  created: number
}

/**
 * Thin wrapper over the Tauri commands exposed by `src-tauri/src/docker.rs`.
 * The whole app talks to Docker through here.
 */
export function useDocker() {
  return {
    getEndpoint: () => invoke<string>('get_endpoint'),
    setEndpoint: (endpoint: string) => invoke<void>('set_endpoint', { endpoint }),
    testConnection: () => invoke<EngineInfo>('test_connection'),
    listContainers: () => invoke<ContainerInfo[]>('list_containers'),
    containerAction: (id: string, action: ContainerAction) =>
      invoke<void>('container_action', { id, action }),
    removeContainer: (id: string, force: boolean) =>
      invoke<void>('remove_container', { id, force }),
    inspectContainer: (id: string) => invoke<ContainerDetails>('inspect_container', { id }),
    streamLogs: (
      id: string,
      tail: string,
      timestamps: boolean,
      follow: boolean,
      onLog: (chunk: LogChunk) => void,
    ) => {
      const channel = new Channel<LogChunk>()
      channel.onmessage = onLog
      return invoke<number>('stream_logs', { id, tail, timestamps, follow, onLog: channel })
    },
    stopLogs: (session: number) => invoke<void>('stop_logs', { session }),
    saveTextFile: (defaultName: string, contents: string) =>
      invoke<string | null>('save_text_file', { defaultName, contents }),
    startTerminal: (id: string, cmd: string[], onOutput: (bytes: Uint8Array) => void) => {
      const channel = new Channel<number[]>()
      channel.onmessage = (data) => onOutput(new Uint8Array(data))
      return invoke<number>('start_terminal', { id, cmd, onOutput: channel })
    },
    terminalWrite: (session: number, data: string) =>
      invoke<void>('terminal_write', { session, data }),
    resizeTerminal: (session: number, rows: number, cols: number) =>
      invoke<void>('resize_terminal', { session, rows, cols }),
    terminalClose: (session: number) => invoke<void>('terminal_close', { session }),
    watchEvents: () => invoke<void>('watch_events'),
    watchStats: (ids: string[]) => invoke<void>('watch_stats', { ids }),
    listImages: () => invoke<ImageInfo[]>('list_images'),
    removeImage: (id: string, force: boolean) => invoke<void>('remove_image', { id, force }),
    pruneImages: (danglingOnly: boolean) =>
      invoke<PruneResult>('prune_images', { danglingOnly }),
    pullImage: (image: string, tag: string, onProgress: (p: PullProgress) => void) => {
      const channel = new Channel<PullProgress>()
      channel.onmessage = onProgress
      return invoke<void>('pull_image', { image, tag, onProgress: channel })
    },
    searchImages: (term: string) => invoke<ImageSearchResult[]>('search_images', { term }),
    imageHistory: (id: string) => invoke<HistoryLayer[]>('image_history', { id }),
    tagImage: (id: string, repo: string, tag: string) =>
      invoke<void>('tag_image', { id, repo, tag }),
    runContainer: (config: RunConfig) => invoke<string>('run_container', { config }),
    listVolumes: () => invoke<VolumeInfo[]>('list_volumes'),
    createVolume: (name: string, driver: string) =>
      invoke<void>('create_volume', { name, driver }),
    removeVolume: (name: string, force: boolean) =>
      invoke<void>('remove_volume', { name, force }),
    pruneVolumes: () => invoke<PruneResult>('prune_volumes'),
    volumeContainers: (volume: string) =>
      invoke<string[]>('volume_containers', { volume }),
    listNetworks: () => invoke<NetworkListItem[]>('list_networks'),
    inspectNetwork: (id: string) => invoke<NetworkDetails>('inspect_network', { id }),
    createNetwork: (name: string, driver: string) =>
      invoke<void>('create_network', { name, driver }),
    removeNetwork: (id: string) => invoke<void>('remove_network', { id }),
    connectNetwork: (network: string, container: string) =>
      invoke<void>('connect_network', { network, container }),
    disconnectNetwork: (network: string, container: string) =>
      invoke<void>('disconnect_network', { network, container }),
    pruneNetworks: () => invoke<PruneResult>('prune_networks'),
    listStacks: () => invoke<StackInfo[]>('list_stacks'),
    stackLifecycle: (project: string, action: 'start' | 'stop' | 'restart') =>
      invoke<void>('stack_lifecycle', { project, action }),
    composeUp: (project: string, workingDir: string, configFiles: string[]) =>
      invoke<string>('compose_up', { project, workingDir, configFiles }),
    composeDown: (project: string, workingDir: string, configFiles: string[]) =>
      invoke<string>('compose_down', { project, workingDir, configFiles }),
    pickComposeFile: () => invoke<PickedCompose | null>('pick_compose_file'),
    composeProjectName: (workingDir: string, configFiles: string[]) =>
      invoke<string>('compose_project_name', { workingDir, configFiles }),
    streamStackLogs: (projects: string[], onLog: (chunk: LogChunk) => void) => {
      const channel = new Channel<LogChunk>()
      channel.onmessage = onLog
      return invoke<void>('stream_stack_logs', { projects, onLog: channel })
    },
    stopStackLogs: () => invoke<void>('stop_stack_logs'),
    systemDf: () => invoke<DiskUsage>('system_df'),
    pruneSystem: (volumes: boolean) => invoke<PruneResult>('prune_system', { volumes }),
  }
}
