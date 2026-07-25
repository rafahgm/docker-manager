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

export interface LogChunk {
  stream: 'stdout' | 'stderr' | 'stdin'
  text: string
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
  }
}
