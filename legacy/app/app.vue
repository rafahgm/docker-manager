<script setup lang="ts">
import { h, resolveComponent } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { isPermissionGranted, requestPermission, sendNotification } from '@tauri-apps/plugin-notification'
import type { Column } from '@tanstack/vue-table'
import type { DropdownMenuItem, TableColumn } from '@nuxt/ui'
import type { ContainerAction, ContainerDetails, ContainerInfo, DiskUsage, DockerEvent, EngineInfo, LogChunk, StatSample } from './composables/useDocker'

const docker = useDocker()
const toast = useToast()

const endpoint = ref('')
const engine = ref<EngineInfo | null>(null)
const containers = ref<ContainerInfo[]>([])
const error = ref('')
const loading = ref(false)

// --- Notificações desktop ---
let notifyEnabled = false
async function initNotifications() {
  try {
    notifyEnabled = await isPermissionGranted()
    if (!notifyEnabled) notifyEnabled = (await requestPermission()) === 'granted'
  } catch {
    notifyEnabled = false
  }
}
function notify(title: string, body?: string) {
  if (!notifyEnabled) return
  try {
    sendNotification({ title, body })
  } catch {
    /* ignore */
  }
}

// --- Saúde da conexão + reconexão automática ---
const health = ref<'connected' | 'reconnecting' | 'disconnected'>('disconnected')
let healthTimer: ReturnType<typeof setInterval> | null = null

async function checkHealth() {
  if (!engine.value) return
  try {
    await docker.testConnection()
    if (health.value !== 'connected') {
      // Recovered: refresh data and re-establish the event/stats watchers.
      health.value = 'connected'
      error.value = ''
      notify('Docker reconectado', endpoint.value)
      await refresh()
      await startWatching()
    }
  } catch {
    if (health.value === 'connected') notify('Conexão com o Docker perdida', endpoint.value)
    health.value = 'reconnecting'
  }
}

function startHealthMonitor() {
  if (!healthTimer) healthTimer = setInterval(checkHealth, 5000)
}

// --- Tema ---
const colorMode = useColorMode()
function toggleTheme() {
  colorMode.preference = colorMode.value === 'dark' ? 'light' : 'dark'
}

// --- Atalhos de teclado ---
// r: atualizar · 1-5: trocar de aba · t: tema. Ignorados ao digitar em campos.
function onKeydown(e: KeyboardEvent) {
  const t = e.target as HTMLElement | null
  if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.isContentEditable)) return
  if (e.metaKey || e.ctrlKey || e.altKey) return
  if (e.key === 't') {
    toggleTheme()
    return
  }
  if (!engine.value) return
  const tabByKey: Record<string, string> = {
    '1': 'containers',
    '2': 'images',
    '3': 'volumes',
    '4': 'networks',
    '5': 'stacks',
  }
  if (e.key === 'r') refresh()
  else if (tabByKey[e.key]) activeTab.value = tabByKey[e.key]!
}

// --- Conexões salvas (multi-contexto) ---
interface Connection {
  name: string
  endpoint: string
}
const connections = ref<Connection[]>([])
const selectedConnection = ref('')
const saveOpen = ref(false)
const saveName = ref('')

const connectionItems = computed(() =>
  connections.value.map((c) => ({ label: `${c.name} — ${c.endpoint}`, value: c.endpoint })),
)

function loadConnections() {
  try {
    const raw = localStorage.getItem('dm.connections')
    if (raw) connections.value = JSON.parse(raw)
    const last = localStorage.getItem('dm.endpoint')
    if (last) endpoint.value = last
  } catch {
    /* ignore corrupt storage */
  }
}

watch(
  connections,
  (v) => {
    try {
      localStorage.setItem('dm.connections', JSON.stringify(v))
    } catch {
      /* ignore */
    }
  },
  { deep: true },
)

async function selectConnection(ep: string) {
  if (!ep) return
  endpoint.value = ep
  await connect()
}

function saveConnection() {
  const name = saveName.value.trim()
  if (!name || !endpoint.value.trim()) return
  const existing = connections.value.find((c) => c.name === name)
  if (existing) existing.endpoint = endpoint.value.trim()
  else connections.value.push({ name, endpoint: endpoint.value.trim() })
  saveOpen.value = false
  saveName.value = ''
}

function removeConnection() {
  const ep = selectedConnection.value
  connections.value = connections.value.filter((c) => c.endpoint !== ep)
  selectedConnection.value = ''
}

onMounted(async () => {
  loadConnections()
  initNotifications()
  window.addEventListener('keydown', onKeydown)
  if (!endpoint.value) {
    try {
      endpoint.value = await docker.getEndpoint()
    } catch (e) {
      error.value = String(e)
    }
  }
})

async function connect() {
  error.value = ''
  loading.value = true
  try {
    await docker.setEndpoint(endpoint.value)
    engine.value = await docker.testConnection()
    try {
      localStorage.setItem('dm.endpoint', endpoint.value)
    } catch {
      /* ignore */
    }
    health.value = 'connected'
    await refresh()
    await startWatching()
    startHealthMonitor()
  } catch (e) {
    engine.value = null
    health.value = 'disconnected'
    error.value = String(e)
  } finally {
    loading.value = false
  }
}

async function refresh() {
  error.value = ''
  loading.value = true
  try {
    containers.value = await docker.listContainers()
    syncStatsWatch()
  } catch (e) {
    error.value = String(e)
  } finally {
    loading.value = false
  }
}

// --- Métricas em tempo real (stats) ---

const STAT_HISTORY = 40
const stats = reactive<Record<string, StatSample>>({})
const statHistory = reactive<Record<string, { cpu: number[]; mem: number[] }>>({})
// Per-second rates derived from consecutive cumulative samples (~1 Hz stream).
const statRates = reactive<Record<string, { rx: number; tx: number; read: number; write: number }>>({})
const prevTotals: Record<string, StatSample> = {}

function onStat(s: StatSample) {
  const prev = prevTotals[s.id]
  if (prev) {
    statRates[s.id] = {
      rx: Math.max(0, s.netRx - prev.netRx),
      tx: Math.max(0, s.netTx - prev.netTx),
      read: Math.max(0, s.blkRead - prev.blkRead),
      write: Math.max(0, s.blkWrite - prev.blkWrite),
    }
  }
  prevTotals[s.id] = s

  stats[s.id] = s
  const h = (statHistory[s.id] ??= { cpu: [], mem: [] })
  h.cpu.push(s.cpuPct)
  h.mem.push(s.memPct)
  if (h.cpu.length > STAT_HISTORY) h.cpu.shift()
  if (h.mem.length > STAT_HISTORY) h.mem.shift()
}

// Restart the stats streams only when the set of running containers changes.
let lastStatsKey = ''
function syncStatsWatch() {
  const ids = containers.value
    .filter((c) => c.state === 'running')
    .map((c) => c.id)
    .sort()
  const key = ids.join(',')
  if (key === lastStatsKey) return
  lastStatsKey = key
  docker.watchStats(ids)
}

function formatBytes(n: number) {
  if (n < 1024) return `${n} B`
  const units = ['KB', 'MB', 'GB', 'TB']
  let v = n / 1024
  let i = 0
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024
    i++
  }
  return `${v.toFixed(1)} ${units[i]}`
}

// Reactive updates: subscribe to the daemon's container events (via Rust) and
// refresh the list on each, debounced so a burst collapses into one reload.
let unlisten: UnlistenFn | null = null
let unlistenStats: UnlistenFn | null = null
let refreshTimer: ReturnType<typeof setTimeout> | null = null

function scheduleRefresh() {
  if (refreshTimer) clearTimeout(refreshTimer)
  refreshTimer = setTimeout(() => refresh(), 250)
}

async function startWatching() {
  await docker.watchEvents()
  if (!unlisten) {
    unlisten = await listen<DockerEvent>('docker-event', (e) => {
      scheduleRefresh()
      if (e.payload.action === 'die') notify('Container parou', e.payload.id.slice(0, 12))
    })
  }
  if (!unlistenStats) {
    unlistenStats = await listen<StatSample>('stats-event', (e) => onStat(e.payload))
  }
  syncStatsWatch()
}

onBeforeUnmount(() => {
  unlisten?.()
  unlistenStats?.()
  if (refreshTimer) clearTimeout(refreshTimer)
  if (healthTimer) clearInterval(healthTimer)
  window.removeEventListener('keydown', onKeydown)
  stopCurrentLogs()
})

function stateColor(state: string): 'success' | 'warning' | 'neutral' {
  if (state === 'running') return 'success'
  if (state === 'paused') return 'warning'
  return 'neutral'
}

// Navegação entre containers e imagens.
const activeTab = ref('containers')

async function onImageRan() {
  activeTab.value = 'containers'
  await refresh()
}

// --- Limpeza de disco (prune global) ---
const cleanupOpen = ref(false)
const disk = ref<DiskUsage | null>(null)
const diskLoading = ref(false)
const pruneVolumes = ref(false)
const pruning = ref(false)

async function loadDisk() {
  diskLoading.value = true
  try {
    disk.value = await docker.systemDf()
  } catch (e) {
    toast.add({ title: 'Falha ao ler uso de disco', description: String(e), color: 'error' })
  } finally {
    diskLoading.value = false
  }
}

async function openCleanup() {
  cleanupOpen.value = true
  disk.value = null
  pruneVolumes.value = false
  await loadDisk()
}

async function runPrune() {
  pruning.value = true
  try {
    const res = await docker.pruneSystem(pruneVolumes.value)
    toast.add({
      title: 'Limpeza concluída',
      description: `${res.deleted} itens · ${formatBytes(res.spaceReclaimed)} liberados`,
      color: 'success',
    })
    await loadDisk()
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha na limpeza', description: String(e), color: 'error' })
  } finally {
    pruning.value = false
  }
}
const tabs = [
  { label: 'Containers', icon: 'i-lucide-box', slot: 'containers' as const },
  { label: 'Imagens', icon: 'i-lucide-layers', slot: 'images' as const },
  { label: 'Volumes', icon: 'i-lucide-database', slot: 'volumes' as const },
  { label: 'Networks', icon: 'i-lucide-network', slot: 'networks' as const },
  { label: 'Compose', icon: 'i-lucide-layers-3', slot: 'stacks' as const },
]

// --- Busca, filtro e ordenação ---

const search = ref('')
const stateFilter = ref<'all' | 'running' | 'paused' | 'stopped'>('all')
const stateOptions = [
  { label: 'Todos', value: 'all' },
  { label: 'Rodando', value: 'running' },
  { label: 'Pausado', value: 'paused' },
  { label: 'Parado', value: 'stopped' },
]
const sorting = ref([{ id: 'name', desc: false }])

const filteredContainers = computed(() => {
  const q = search.value.trim().toLowerCase()
  return containers.value.filter((c) => {
    const matchesText = !q || c.name.toLowerCase().includes(q) || c.image.toLowerCase().includes(q)
    const matchesState =
      stateFilter.value === 'all' ||
      (stateFilter.value === 'running' && c.state === 'running') ||
      (stateFilter.value === 'paused' && c.state === 'paused') ||
      (stateFilter.value === 'stopped' && c.state !== 'running' && c.state !== 'paused')
    return matchesText && matchesState
  })
})

const UButton = resolveComponent('UButton')

function sortableHeader(label: string) {
  return ({ column }: { column: Column<ContainerInfo> }) => {
    const sorted = column.getIsSorted()
    return h(UButton, {
      label,
      color: 'neutral',
      variant: 'ghost',
      size: 'sm',
      class: '-mx-2.5',
      trailingIcon:
        sorted === 'asc'
          ? 'i-lucide-arrow-up'
          : sorted === 'desc'
            ? 'i-lucide-arrow-down'
            : 'i-lucide-arrow-up-down',
      onClick: () => column.toggleSorting(column.getIsSorted() === 'asc'),
    })
  }
}

const columns: TableColumn<ContainerInfo>[] = [
  { accessorKey: 'name', header: sortableHeader('Nome') },
  { accessorKey: 'image', header: sortableHeader('Imagem') },
  { accessorKey: 'state', header: sortableHeader('Estado') },
  { id: 'cpu', header: 'CPU' },
  { id: 'mem', header: 'Memória' },
  { accessorKey: 'status', header: 'Status' },
  { accessorKey: 'ports', header: 'Portas' },
  { id: 'actions', header: '' },
]

// --- Ações de ciclo de vida ---

const actingId = ref<string | null>(null)

// Confirmação para ações destrutivas (kill / remove).
const confirmOpen = ref(false)
const pending = ref<{ container: ContainerInfo; action: ContainerAction | 'remove'; label: string } | null>(null)

async function runAction(container: ContainerInfo, action: ContainerAction) {
  actingId.value = container.id
  try {
    await docker.containerAction(container.id, action)
    toast.add({ title: `${container.name}`, description: `${action} concluído`, color: 'success' })
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha na ação', description: String(e), color: 'error' })
  } finally {
    actingId.value = null
  }
}

async function runRemove(container: ContainerInfo) {
  actingId.value = container.id
  try {
    await docker.removeContainer(container.id, true)
    toast.add({ title: `${container.name} removido`, color: 'success' })
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha ao remover', description: String(e), color: 'error' })
  } finally {
    actingId.value = null
  }
}

function askConfirm(container: ContainerInfo, action: ContainerAction | 'remove') {
  const labels: Record<string, string> = { kill: 'Matar container', remove: 'Remover container' }
  pending.value = { container, action, label: labels[action] ?? action }
  confirmOpen.value = true
}

async function onConfirm() {
  const p = pending.value
  confirmOpen.value = false
  if (!p) return
  if (p.action === 'remove') await runRemove(p.container)
  else await runAction(p.container, p.action)
  pending.value = null
}

// --- Painel de detalhes (inspect) ---

const detailsOpen = ref(false)
const details = ref<ContainerDetails | null>(null)
const detailsName = ref('')
const detailsLoading = ref(false)
const detailsError = ref('')

async function openDetails(c: ContainerInfo) {
  detailsName.value = c.name
  detailsError.value = ''
  details.value = null
  detailsLoading.value = true
  detailsOpen.value = true
  try {
    details.value = await docker.inspectContainer(c.id)
  } catch (e) {
    detailsError.value = String(e)
  } finally {
    detailsLoading.value = false
  }
}

function shortId(id: string) {
  return id.replace(/^sha256:/, '').slice(0, 12)
}

// --- Logs em streaming ---

const logsOpen = ref(false)
const logsName = ref('')
const logsContainerId = ref('')
const logLines = ref<LogChunk[]>([])
const logSession = ref<number | null>(null)
const logFollow = ref(true)
const logTimestamps = ref(false)
const logSearch = ref('')
const logsError = ref('')
const logsBusy = ref(false)
const logBox = ref<HTMLElement | null>(null)

const MAX_LOG_LINES = 5000

const filteredLogLines = computed(() => {
  const q = logSearch.value.trim().toLowerCase()
  if (!q) return logLines.value
  return logLines.value.filter((l) => l.text.toLowerCase().includes(q))
})

function appendChunk(chunk: LogChunk) {
  for (const line of chunk.text.split('\n')) {
    if (line.length) logLines.value.push({ stream: chunk.stream, text: line })
  }
  if (logLines.value.length > MAX_LOG_LINES) {
    logLines.value.splice(0, logLines.value.length - MAX_LOG_LINES)
  }
}

async function stopCurrentLogs() {
  if (logSession.value != null) {
    await docker.stopLogs(logSession.value)
    logSession.value = null
  }
}

async function restartLogs() {
  await stopCurrentLogs()
  logLines.value = []
  logsError.value = ''
  logsBusy.value = true
  try {
    logSession.value = await docker.streamLogs(
      logsContainerId.value,
      'all',
      logTimestamps.value,
      logFollow.value,
      appendChunk,
    )
  } catch (e) {
    logsError.value = String(e)
  } finally {
    logsBusy.value = false
  }
}

async function openLogs(c: ContainerInfo) {
  logsName.value = c.name
  logsContainerId.value = c.id
  logsOpen.value = true
  await restartLogs()
}

// --- Terminal (exec) ---

const terminalOpen = ref(false)
const terminalName = ref('')
const terminalContainerId = ref('')

function openTerminal(c: ContainerInfo) {
  terminalName.value = c.name
  terminalContainerId.value = c.id
  terminalOpen.value = true
}

async function downloadLogs() {
  const text = logLines.value.map((l) => l.text).join('\n')
  try {
    const path = await docker.saveTextFile(`${logsName.value}-logs.txt`, text)
    if (path) toast.add({ title: 'Logs salvos', description: path, color: 'success' })
  } catch (e) {
    toast.add({ title: 'Falha ao salvar', description: String(e), color: 'error' })
  }
}

watch([logFollow, logTimestamps], () => {
  if (logsOpen.value) restartLogs()
})

watch(logsOpen, (open) => {
  if (!open) stopCurrentLogs()
})

watch(
  () => logLines.value.length,
  async () => {
    if (!logFollow.value) return
    await nextTick()
    if (logBox.value) logBox.value.scrollTop = logBox.value.scrollHeight
  },
)

// Itens do menu por container, conforme o estado atual.
function rowActions(c: ContainerInfo): DropdownMenuItem[][] {
  const running = c.state === 'running'
  const paused = c.state === 'paused'

  const lifecycle: DropdownMenuItem[] = [
    { label: 'Detalhes', icon: 'i-lucide-info', onSelect: () => openDetails(c) },
    { label: 'Logs', icon: 'i-lucide-scroll-text', onSelect: () => openLogs(c) },
  ]
  if (!running && !paused) {
    lifecycle.push({ label: 'Iniciar', icon: 'i-lucide-play', onSelect: () => runAction(c, 'start') })
  }
  if (running) {
    lifecycle.push(
      { label: 'Terminal', icon: 'i-lucide-square-terminal', onSelect: () => openTerminal(c) },
      { label: 'Parar', icon: 'i-lucide-square', onSelect: () => runAction(c, 'stop') },
      { label: 'Reiniciar', icon: 'i-lucide-rotate-cw', onSelect: () => runAction(c, 'restart') },
      { label: 'Pausar', icon: 'i-lucide-pause', onSelect: () => runAction(c, 'pause') },
    )
  }
  if (paused) {
    lifecycle.push(
      { label: 'Retomar', icon: 'i-lucide-play', onSelect: () => runAction(c, 'unpause') },
      { label: 'Parar', icon: 'i-lucide-square', onSelect: () => runAction(c, 'stop') },
    )
  }

  const danger: DropdownMenuItem[] = []
  if (running || paused) {
    danger.push({ label: 'Matar (kill)', icon: 'i-lucide-zap', color: 'error', onSelect: () => askConfirm(c, 'kill') })
  }
  danger.push({ label: 'Remover', icon: 'i-lucide-trash-2', color: 'error', onSelect: () => askConfirm(c, 'remove') })

  return [lifecycle, danger]
}
</script>

<template>
  <UApp>
    <div class="max-w-5xl mx-auto p-6 space-y-5">
      <div class="flex items-center gap-2">
        <UIcon name="i-lucide-container" class="text-2xl text-primary" />
        <h1 class="text-2xl font-bold">Docker Manager</h1>
        <UButton
          v-if="engine"
          icon="i-lucide-brush-cleaning"
          color="neutral"
          variant="ghost"
          class="ml-auto"
          aria-label="Limpeza de disco"
          @click="openCleanup"
        />
        <UButton
          :icon="colorMode.value === 'dark' ? 'i-lucide-sun' : 'i-lucide-moon'"
          color="neutral"
          variant="ghost"
          :class="engine ? '' : 'ml-auto'"
          aria-label="Alternar tema"
          @click="toggleTheme"
        />
      </div>

      <UCollapsible>
        <UButton
          label="Windows + WSL — como expor o Docker via TCP"
          color="neutral"
          variant="subtle"
          trailing-icon="i-lucide-chevron-down"
          block
          class="justify-between"
        />
        <template #content>
          <div class="p-4 text-sm text-muted space-y-3 border border-default border-t-0 rounded-b-md">
            <p>
              No Windows, o app conecta ao Docker que roda no WSL por TCP em
              <code class="text-highlighted">tcp://localhost:2375</code>. Habilite a
              exposição TCP uma vez, conforme o seu setup:
            </p>

            <div>
              <p class="font-medium text-highlighted">Docker Desktop</p>
              <ol class="list-decimal list-inside space-y-0.5 mt-1">
                <li>Settings → General</li>
                <li>Marque <em>“Expose daemon on tcp://localhost:2375 without TLS”</em></li>
                <li><em>Apply &amp; Restart</em></li>
              </ol>
            </div>

            <div>
              <p class="font-medium text-highlighted">Docker Engine dentro do WSL (sem Docker Desktop)</p>
              <ol class="list-decimal list-inside space-y-1 mt-1">
                <li>
                  Crie <code class="text-highlighted">/etc/systemd/system/docker.service.d/override.conf</code>:
                  <pre class="mt-1 p-2 rounded-md bg-elevated text-xs overflow-x-auto">[Service]
ExecStart=
ExecStart=/usr/bin/dockerd -H unix:///var/run/docker.sock -H tcp://127.0.0.1:2375</pre>
                </li>
                <li><code class="text-highlighted">sudo systemctl daemon-reload &amp;&amp; sudo systemctl restart docker</code></li>
              </ol>
            </div>

            <UAlert
              color="warning"
              variant="subtle"
              icon="i-lucide-triangle-alert"
              description="TCP sem TLS não tem autenticação: qualquer processo local passa a ter acesso ao Docker. Prefira 127.0.0.1 a 0.0.0.0."
            />
          </div>
        </template>
      </UCollapsible>

      <UCard>
        <div v-if="connections.length" class="flex items-end gap-2 flex-wrap mb-3">
          <UFormField label="Conexões salvas" class="flex-1 min-w-64">
            <USelect
              v-model="selectedConnection"
              :items="connectionItems"
              placeholder="Selecionar conexão"
              class="w-full"
              @update:model-value="selectConnection($event as string)"
            />
          </UFormField>
          <UButton
            :disabled="!selectedConnection"
            color="neutral"
            variant="subtle"
            icon="i-lucide-trash-2"
            aria-label="Remover conexão"
            @click="removeConnection"
          />
        </div>
        <div class="flex items-end gap-3 flex-wrap">
          <UFormField label="Endpoint" class="flex-1 min-w-64">
            <UInput
              v-model="endpoint"
              placeholder="unix:///var/run/docker.sock"
              spellcheck="false"
              class="w-full font-mono"
            />
          </UFormField>
          <UButton :loading="loading" icon="i-lucide-plug" @click="connect">Conectar</UButton>
          <UButton
            color="neutral"
            variant="subtle"
            icon="i-lucide-save"
            :disabled="!endpoint.trim()"
            @click="saveOpen = true"
          >
            Salvar
          </UButton>
          <UButton
            :loading="loading"
            :disabled="!engine"
            color="neutral"
            variant="subtle"
            icon="i-lucide-refresh-cw"
            @click="refresh"
          >
            Atualizar
          </UButton>
        </div>
      </UCard>

      <UAlert
        v-if="error"
        color="error"
        variant="subtle"
        icon="i-lucide-triangle-alert"
        :description="error"
      />

      <UAlert
        v-if="engine && health === 'reconnecting'"
        color="warning"
        variant="subtle"
        icon="i-lucide-loader-circle"
        title="Conexão perdida — reconectando…"
        :description="`Tentando restabelecer ${endpoint}`"
        :ui="{ icon: 'animate-spin' }"
      />
      <UAlert
        v-else-if="engine"
        color="success"
        variant="subtle"
        icon="i-lucide-circle-check"
        :title="`Conectado — Docker ${engine.version}`"
        :description="`API ${engine.apiVersion} · ${engine.os}/${engine.arch}`"
      />

      <UTabs v-if="engine" v-model="activeTab" :items="tabs" variant="link" class="w-full">
        <template #containers>
      <UCard>
        <div class="flex gap-2 mb-3 flex-wrap">
          <UInput
            v-model="search"
            icon="i-lucide-search"
            placeholder="Buscar por nome ou imagem"
            class="flex-1 min-w-56"
          />
          <USelect v-model="stateFilter" :items="stateOptions" class="w-40" />
          <span class="text-sm text-muted self-center">
            {{ filteredContainers.length }} de {{ containers.length }}
          </span>
        </div>
        <UTable
          v-model:sorting="sorting"
          :data="filteredContainers"
          :columns="columns"
          :loading="loading"
        >
          <template #state-cell="{ row }">
            <UBadge :color="stateColor(row.original.state)" variant="subtle">
              {{ row.original.state }}
            </UBadge>
          </template>
          <template #cpu-cell="{ row }">
            <div v-if="stats[row.original.id]" class="flex items-center gap-2 text-primary">
              <Sparkline :data="statHistory[row.original.id]?.cpu ?? []" :max="100" />
              <span class="text-highlighted tabular-nums w-12">
                {{ stats[row.original.id]!.cpuPct.toFixed(1) }}%
              </span>
            </div>
            <span v-else class="text-muted">—</span>
          </template>
          <template #mem-cell="{ row }">
            <div v-if="stats[row.original.id]" class="flex items-center gap-2 text-info">
              <Sparkline :data="statHistory[row.original.id]?.mem ?? []" :max="100" />
              <span class="text-highlighted tabular-nums whitespace-nowrap">
                {{ stats[row.original.id]!.memPct.toFixed(0) }}%
                <span class="text-muted">· {{ formatBytes(stats[row.original.id]!.memUsage) }}</span>
              </span>
            </div>
            <span v-else class="text-muted">—</span>
          </template>
          <template #ports-cell="{ row }">
            <span class="font-mono text-xs">{{ row.original.ports.join(', ') }}</span>
          </template>
          <template #actions-cell="{ row }">
            <div class="flex justify-end">
              <UDropdownMenu :items="rowActions(row.original)" :content="{ align: 'end' }">
                <UButton
                  icon="i-lucide-ellipsis-vertical"
                  color="neutral"
                  variant="ghost"
                  size="sm"
                  :loading="actingId === row.original.id"
                  aria-label="Ações"
                />
              </UDropdownMenu>
            </div>
          </template>
          <template #empty>
            <span class="text-muted">Nenhum container encontrado.</span>
          </template>
        </UTable>
      </UCard>
        </template>
        <template #images>
          <AppImages @ran="onImageRan" />
        </template>
        <template #volumes>
          <AppVolumes />
        </template>
        <template #networks>
          <AppNetworks />
        </template>
        <template #stacks>
          <AppStacks />
        </template>
      </UTabs>
    </div>

    <UModal v-model:open="cleanupOpen" title="Limpeza de disco">
      <template #body>
        <div v-if="diskLoading" class="text-muted text-sm">Carregando…</div>
        <div v-else-if="disk" class="space-y-2 text-sm">
          <div class="flex justify-between">
            <span class="text-muted">Imagens ({{ disk.imagesCount }})</span>
            <span class="tabular-nums">{{ formatBytes(disk.imagesSize) }}</span>
          </div>
          <div class="flex justify-between">
            <span class="text-muted">Containers ({{ disk.containersCount }})</span>
            <span class="tabular-nums">{{ formatBytes(disk.containersSize) }}</span>
          </div>
          <div class="flex justify-between">
            <span class="text-muted">Volumes ({{ disk.volumesCount }})</span>
            <span class="tabular-nums">{{ formatBytes(disk.volumesSize) }}</span>
          </div>
          <div class="flex justify-between">
            <span class="text-muted">Build cache</span>
            <span class="tabular-nums">{{ formatBytes(disk.buildCacheSize) }}</span>
          </div>
          <USeparator />
          <USwitch v-model="pruneVolumes" label="Incluir volumes não usados (apaga dados)" />
          <p class="text-xs text-muted">
            Remove containers parados, imagens e networks não usadas{{ pruneVolumes ? ' e volumes' : '' }}.
          </p>
        </div>
      </template>
      <template #footer>
        <div class="flex justify-end gap-2 w-full">
          <UButton color="neutral" variant="subtle" :disabled="pruning" @click="cleanupOpen = false">
            Fechar
          </UButton>
          <UButton color="error" icon="i-lucide-brush-cleaning" :loading="pruning" @click="runPrune">
            Limpar
          </UButton>
        </div>
      </template>
    </UModal>

    <UModal v-model:open="saveOpen" title="Salvar conexão">
      <template #body>
        <UFormField label="Nome" :hint="endpoint">
          <UInput v-model="saveName" placeholder="ex.: WSL local" class="w-full" @keydown.enter="saveConnection" />
        </UFormField>
      </template>
      <template #footer>
        <div class="flex justify-end gap-2 w-full">
          <UButton color="neutral" variant="subtle" @click="saveOpen = false">Cancelar</UButton>
          <UButton :disabled="!saveName.trim()" @click="saveConnection">Salvar</UButton>
        </div>
      </template>
    </UModal>

    <UModal v-model:open="confirmOpen" :title="pending?.label">
      <template #body>
        <p class="text-sm text-muted">
          Container <strong class="text-highlighted">{{ pending?.container.name }}</strong>.
          {{
            pending?.action === 'remove'
              ? 'O container será removido permanentemente (com force). Esta ação não pode ser desfeita.'
              : 'O processo será encerrado imediatamente (SIGKILL).'
          }}
        </p>
      </template>
      <template #footer>
        <div class="flex justify-end gap-2 w-full">
          <UButton color="neutral" variant="subtle" @click="confirmOpen = false">Cancelar</UButton>
          <UButton color="error" @click="onConfirm">Confirmar</UButton>
        </div>
      </template>
    </UModal>

    <USlideover v-model:open="detailsOpen" :title="detailsName" :ui="{ content: 'max-w-xl' }">
      <template #body>
        <div v-if="detailsLoading" class="flex items-center gap-2 text-muted">
          <UIcon name="i-lucide-loader-circle" class="animate-spin" /> Carregando…
        </div>

        <UAlert
          v-else-if="detailsError"
          color="error"
          variant="subtle"
          icon="i-lucide-triangle-alert"
          :description="detailsError"
        />

        <div v-else-if="details" class="space-y-5 text-sm">
          <div class="flex flex-wrap items-center gap-2">
            <UBadge :color="stateColor(details.state)" variant="subtle">{{ details.state }}</UBadge>
            <code class="text-xs text-muted">{{ shortId(details.id) }}</code>
          </div>

          <div v-if="stats[details.id]" class="grid grid-cols-2 gap-3">
            <div class="rounded-md border border-default p-3">
              <p class="text-xs text-muted mb-1">CPU</p>
              <div class="flex items-center justify-between gap-2 text-primary">
                <span class="text-lg font-semibold text-highlighted tabular-nums">
                  {{ stats[details.id]!.cpuPct.toFixed(1) }}%
                </span>
                <Sparkline :data="statHistory[details.id]?.cpu ?? []" :max="100" :width="90" :height="28" />
              </div>
            </div>
            <div class="rounded-md border border-default p-3">
              <p class="text-xs text-muted mb-1">Memória</p>
              <div class="flex items-center justify-between gap-2 text-info">
                <span class="text-lg font-semibold text-highlighted tabular-nums">
                  {{ stats[details.id]!.memPct.toFixed(0) }}%
                </span>
                <Sparkline :data="statHistory[details.id]?.mem ?? []" :max="100" :width="90" :height="28" />
              </div>
              <p class="text-xs text-muted mt-1">
                {{ formatBytes(stats[details.id]!.memUsage) }} / {{ formatBytes(stats[details.id]!.memLimit) }}
              </p>
            </div>
            <div class="rounded-md border border-default p-3">
              <p class="text-xs text-muted mb-1">Rede</p>
              <p class="text-sm tabular-nums">
                ↓ {{ formatBytes(statRates[details.id]?.rx ?? 0) }}/s ·
                ↑ {{ formatBytes(statRates[details.id]?.tx ?? 0) }}/s
              </p>
            </div>
            <div class="rounded-md border border-default p-3">
              <p class="text-xs text-muted mb-1">Disco I/O</p>
              <p class="text-sm tabular-nums">
                R {{ formatBytes(statRates[details.id]?.read ?? 0) }}/s ·
                W {{ formatBytes(statRates[details.id]?.write ?? 0) }}/s
              </p>
            </div>
          </div>

          <div class="space-y-1">
            <div class="flex gap-2">
              <span class="text-muted w-28 shrink-0">Imagem</span>
              <span class="font-mono break-all">{{ details.image }}</span>
            </div>
            <div class="flex gap-2">
              <span class="text-muted w-28 shrink-0">Comando</span>
              <span class="font-mono break-all">{{ details.command || '—' }}</span>
            </div>
            <div class="flex gap-2">
              <span class="text-muted w-28 shrink-0">Criado</span>
              <span>{{ details.created }}</span>
            </div>
            <div class="flex gap-2">
              <span class="text-muted w-28 shrink-0">Restart policy</span>
              <span>{{ details.restartPolicy }}</span>
            </div>
          </div>

          <div v-if="details.ports.length">
            <p class="font-medium text-highlighted mb-1">Portas</p>
            <div class="flex flex-wrap gap-1">
              <UBadge v-for="p in details.ports" :key="p" color="neutral" variant="subtle" class="font-mono">
                {{ p }}
              </UBadge>
            </div>
          </div>

          <div v-if="details.networks.length">
            <p class="font-medium text-highlighted mb-1">Redes</p>
            <div class="space-y-2">
              <div v-for="n in details.networks" :key="n.name" class="rounded-md border border-default p-2">
                <p class="font-medium">{{ n.name }}</p>
                <p class="text-xs text-muted font-mono">
                  IP {{ n.ipAddress || '—' }} · GW {{ n.gateway || '—' }} · MAC {{ n.macAddress || '—' }}
                </p>
              </div>
            </div>
          </div>

          <div v-if="details.mounts.length">
            <p class="font-medium text-highlighted mb-1">Volumes / mounts</p>
            <div class="space-y-1">
              <div v-for="(m, i) in details.mounts" :key="i" class="text-xs font-mono break-all">
                <span class="text-muted">{{ m.typ }}</span>
                {{ m.source || '(anon)' }} → {{ m.destination }}
                <span class="text-muted">({{ m.rw ? 'rw' : 'ro' }})</span>
              </div>
            </div>
          </div>

          <div v-if="details.env.length">
            <p class="font-medium text-highlighted mb-1">Variáveis de ambiente</p>
            <pre class="p-2 rounded-md bg-elevated text-xs overflow-x-auto max-h-56 overflow-y-auto">{{ details.env.join('\n') }}</pre>
          </div>

          <div v-if="details.labels.length">
            <p class="font-medium text-highlighted mb-1">Labels</p>
            <div class="space-y-0.5">
              <div v-for="l in details.labels" :key="l.key" class="text-xs font-mono break-all">
                <span class="text-highlighted">{{ l.key }}</span>
                <span class="text-muted"> = </span>{{ l.value }}
              </div>
            </div>
          </div>
        </div>
      </template>
    </USlideover>

    <USlideover
      v-model:open="logsOpen"
      :title="`Logs — ${logsName}`"
      :ui="{ content: 'max-w-3xl' }"
    >
      <template #body>
        <div class="flex flex-col gap-3 h-full">
          <div class="flex items-center gap-3 flex-wrap">
            <UInput
              v-model="logSearch"
              icon="i-lucide-search"
              placeholder="Filtrar"
              size="sm"
              class="flex-1 min-w-40"
            />
            <USwitch v-model="logFollow" label="Follow" size="sm" />
            <USwitch v-model="logTimestamps" label="Timestamps" size="sm" />
            <UButton
              icon="i-lucide-eraser"
              color="neutral"
              variant="ghost"
              size="sm"
              aria-label="Limpar"
              @click="logLines = []"
            />
            <UButton
              icon="i-lucide-download"
              color="neutral"
              variant="ghost"
              size="sm"
              aria-label="Baixar"
              :disabled="!logLines.length"
              @click="downloadLogs"
            />
          </div>

          <UAlert
            v-if="logsError"
            color="error"
            variant="subtle"
            icon="i-lucide-triangle-alert"
            :description="logsError"
          />

          <div
            ref="logBox"
            class="flex-1 min-h-64 font-mono text-xs bg-elevated rounded-md p-2 overflow-auto whitespace-pre-wrap break-all"
          >
            <div
              v-for="(l, i) in filteredLogLines"
              :key="i"
              :class="l.stream === 'stderr' ? 'text-error' : ''"
            >{{ l.text }}</div>
            <div v-if="logsBusy && !filteredLogLines.length" class="text-muted">Carregando…</div>
            <div v-else-if="!filteredLogLines.length" class="text-muted">Sem logs.</div>
          </div>
        </div>
      </template>
    </USlideover>

    <USlideover
      v-model:open="terminalOpen"
      :title="`Terminal — ${terminalName}`"
      :ui="{ content: 'max-w-3xl', body: 'h-[70vh]' }"
    >
      <template #body>
        <ClientOnly>
          <AppTerminal
            v-if="terminalOpen"
            :container-id="terminalContainerId"
            :name="terminalName"
          />
        </ClientOnly>
      </template>
    </USlideover>
  </UApp>
</template>
