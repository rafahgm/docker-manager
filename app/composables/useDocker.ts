import { invoke } from '@tauri-apps/api/core'

export interface EngineInfo {
  endpoint: string
  version: string
  apiVersion: string
  os: string
  arch: string
  kernelVersion: string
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
  }
}
