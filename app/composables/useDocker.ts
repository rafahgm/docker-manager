import { invoke } from '@tauri-apps/api/core'

export interface EngineInfo {
  endpoint: string
  version: string
  apiVersion: string
  os: string
  arch: string
  kernelVersion: string
}

export type ContainerAction = 'start' | 'stop' | 'restart' | 'pause' | 'unpause' | 'kill'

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
    watchEvents: () => invoke<void>('watch_events'),
  }
}
