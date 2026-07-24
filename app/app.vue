<script setup lang="ts">
import { h, resolveComponent } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import type { Column } from '@tanstack/vue-table'
import type { DropdownMenuItem, TableColumn } from '@nuxt/ui'
import type { ContainerAction, ContainerInfo, EngineInfo } from './composables/useDocker'

const docker = useDocker()
const toast = useToast()

const endpoint = ref('')
const engine = ref<EngineInfo | null>(null)
const containers = ref<ContainerInfo[]>([])
const error = ref('')
const loading = ref(false)

onMounted(async () => {
  try {
    endpoint.value = await docker.getEndpoint()
  } catch (e) {
    error.value = String(e)
  }
})

async function connect() {
  error.value = ''
  loading.value = true
  try {
    await docker.setEndpoint(endpoint.value)
    engine.value = await docker.testConnection()
    await refresh()
    await startWatching()
  } catch (e) {
    engine.value = null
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
  } catch (e) {
    error.value = String(e)
  } finally {
    loading.value = false
  }
}

// Reactive updates: subscribe to the daemon's container events (via Rust) and
// refresh the list on each, debounced so a burst collapses into one reload.
let unlisten: UnlistenFn | null = null
let refreshTimer: ReturnType<typeof setTimeout> | null = null

function scheduleRefresh() {
  if (refreshTimer) clearTimeout(refreshTimer)
  refreshTimer = setTimeout(() => refresh(), 250)
}

async function startWatching() {
  await docker.watchEvents()
  if (!unlisten) {
    unlisten = await listen('docker-event', () => scheduleRefresh())
  }
}

onBeforeUnmount(() => {
  unlisten?.()
  if (refreshTimer) clearTimeout(refreshTimer)
})

function stateColor(state: string): 'success' | 'warning' | 'neutral' {
  if (state === 'running') return 'success'
  if (state === 'paused') return 'warning'
  return 'neutral'
}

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

// Itens do menu por container, conforme o estado atual.
function rowActions(c: ContainerInfo): DropdownMenuItem[][] {
  const running = c.state === 'running'
  const paused = c.state === 'paused'

  const lifecycle: DropdownMenuItem[] = []
  if (!running && !paused) {
    lifecycle.push({ label: 'Iniciar', icon: 'i-lucide-play', onSelect: () => runAction(c, 'start') })
  }
  if (running) {
    lifecycle.push(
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
        v-if="engine"
        color="success"
        variant="subtle"
        icon="i-lucide-circle-check"
        :title="`Conectado — Docker ${engine.version}`"
        :description="`API ${engine.apiVersion} · ${engine.os}/${engine.arch}`"
      />

      <UCard v-if="engine">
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
    </div>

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
  </UApp>
</template>
