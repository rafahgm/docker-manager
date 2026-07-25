<script setup lang="ts">
import type { TableColumn } from '@nuxt/ui'
import type { NetworkDetails, NetworkListItem } from '../composables/useDocker'

const docker = useDocker()
const toast = useToast()

const networks = ref<NetworkListItem[]>([])
const loading = ref(false)
const error = ref('')
const search = ref('')

async function refresh() {
  error.value = ''
  loading.value = true
  try {
    networks.value = await docker.listNetworks()
  } catch (e) {
    error.value = String(e)
  } finally {
    loading.value = false
  }
}

onMounted(refresh)

const filtered = computed(() => {
  const q = search.value.trim().toLowerCase()
  if (!q) return networks.value
  return networks.value.filter((n) => n.name.toLowerCase().includes(q))
})

// Built-in networks can't be removed.
const builtin = new Set(['bridge', 'host', 'none'])

// Create
const createOpen = ref(false)
const newName = ref('')
const newDriver = ref('bridge')

async function onCreate() {
  if (!newName.value.trim()) return
  createOpen.value = false
  try {
    await docker.createNetwork(newName.value.trim(), newDriver.value.trim() || 'bridge')
    toast.add({ title: 'Network criada', color: 'success' })
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha ao criar', description: String(e), color: 'error' })
  }
  newName.value = ''
}

async function onRemove(n: NetworkListItem) {
  try {
    await docker.removeNetwork(n.id)
    toast.add({ title: 'Network removida', color: 'success' })
    await refresh()
    if (details.value?.id === n.id) detailsOpen.value = false
  } catch (e) {
    toast.add({ title: 'Falha ao remover', description: String(e), color: 'error' })
  }
}

async function onPrune() {
  try {
    const res = await docker.pruneNetworks()
    toast.add({ title: 'Prune concluído', description: `${res.deleted} networks`, color: 'success' })
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha no prune', description: String(e), color: 'error' })
  }
}

// Details + connect/disconnect
const detailsOpen = ref(false)
const details = ref<NetworkDetails | null>(null)
const detailsLoading = ref(false)

async function openDetails(n: NetworkListItem) {
  details.value = null
  detailsLoading.value = true
  detailsOpen.value = true
  try {
    details.value = await docker.inspectNetwork(n.id)
  } catch (e) {
    toast.add({ title: 'Falha ao inspecionar', description: String(e), color: 'error' })
  } finally {
    detailsLoading.value = false
  }
}

async function reloadDetails() {
  if (details.value) details.value = await docker.inspectNetwork(details.value.id)
}

async function onDisconnect(container: string) {
  if (!details.value) return
  try {
    await docker.disconnectNetwork(details.value.name, container)
    toast.add({ title: 'Container desconectado', color: 'success' })
    await reloadDetails()
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha ao desconectar', description: String(e), color: 'error' })
  }
}

// Connect modal
const connectOpen = ref(false)
const containerOptions = ref<{ label: string; value: string }[]>([])
const connectTarget = ref('')

async function openConnect() {
  connectTarget.value = ''
  try {
    const cs = await docker.listContainers()
    containerOptions.value = cs.map((c) => ({ label: c.name, value: c.name }))
  } catch {
    containerOptions.value = []
  }
  connectOpen.value = true
}

async function onConnect() {
  if (!details.value || !connectTarget.value) return
  connectOpen.value = false
  try {
    await docker.connectNetwork(details.value.name, connectTarget.value)
    toast.add({ title: 'Container conectado', color: 'success' })
    await reloadDetails()
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha ao conectar', description: String(e), color: 'error' })
  }
}

const columns: TableColumn<NetworkListItem>[] = [
  { id: 'name', header: 'Nome' },
  { id: 'driver', header: 'Driver' },
  { id: 'scope', header: 'Escopo' },
  { id: 'containers', header: 'Containers' },
  { id: 'actions', header: '' },
]
</script>

<template>
  <UCard>
    <div class="flex gap-2 mb-3 flex-wrap">
      <UInput v-model="search" icon="i-lucide-search" placeholder="Buscar network" class="flex-1 min-w-56" />
      <UButton icon="i-lucide-plus" color="primary" @click="createOpen = true">Criar</UButton>
      <UButton icon="i-lucide-refresh-cw" color="neutral" variant="subtle" :loading="loading" @click="refresh">
        Atualizar
      </UButton>
      <UButton icon="i-lucide-trash-2" color="neutral" variant="subtle" @click="onPrune">Prune</UButton>
    </div>

    <UAlert
      v-if="error"
      color="error"
      variant="subtle"
      icon="i-lucide-triangle-alert"
      :description="error"
      class="mb-3"
    />

    <UTable :data="filtered" :columns="columns" :loading="loading">
      <template #name-cell="{ row }">
        <button type="button" class="font-mono text-xs text-primary hover:underline" @click="openDetails(row.original)">
          {{ row.original.name }}
        </button>
      </template>
      <template #driver-cell="{ row }">{{ row.original.driver }}</template>
      <template #scope-cell="{ row }">{{ row.original.scope }}</template>
      <template #containers-cell="{ row }">
        <UBadge v-if="row.original.containers.length" color="info" variant="subtle">
          {{ row.original.containers.length }}
        </UBadge>
        <span v-else class="text-muted">—</span>
      </template>
      <template #actions-cell="{ row }">
        <div class="flex justify-end">
          <UButton
            v-if="!builtin.has(row.original.name)"
            icon="i-lucide-trash-2"
            color="error"
            variant="ghost"
            size="sm"
            aria-label="Remover"
            @click="onRemove(row.original)"
          />
        </div>
      </template>
      <template #empty>
        <span class="text-muted">Nenhuma network encontrada.</span>
      </template>
    </UTable>

    <UModal v-model:open="createOpen" title="Criar network">
      <template #body>
        <div class="flex gap-2">
          <UFormField label="Nome" class="flex-1">
            <UInput v-model="newName" placeholder="minha-rede" class="w-full font-mono" />
          </UFormField>
          <UFormField label="Driver" class="w-32">
            <UInput v-model="newDriver" placeholder="bridge" class="w-full" />
          </UFormField>
        </div>
      </template>
      <template #footer>
        <div class="flex justify-end gap-2 w-full">
          <UButton color="neutral" variant="subtle" @click="createOpen = false">Cancelar</UButton>
          <UButton :disabled="!newName.trim()" @click="onCreate">Criar</UButton>
        </div>
      </template>
    </UModal>

    <UModal v-model:open="connectOpen" title="Conectar container">
      <template #body>
        <UFormField label="Container">
          <USelect
            v-model="connectTarget"
            :items="containerOptions"
            placeholder="Selecione"
            class="w-full"
          />
        </UFormField>
      </template>
      <template #footer>
        <div class="flex justify-end gap-2 w-full">
          <UButton color="neutral" variant="subtle" @click="connectOpen = false">Cancelar</UButton>
          <UButton :disabled="!connectTarget" @click="onConnect">Conectar</UButton>
        </div>
      </template>
    </UModal>

    <USlideover v-model:open="detailsOpen" :title="details?.name" :ui="{ content: 'max-w-xl' }">
      <template #body>
        <div v-if="detailsLoading" class="text-muted">Carregando…</div>
        <div v-else-if="details" class="space-y-3 text-sm">
          <div class="flex gap-2">
            <span class="text-muted w-24 shrink-0">Driver</span><span>{{ details.driver }}</span>
          </div>
          <div class="flex gap-2">
            <span class="text-muted w-24 shrink-0">Escopo</span><span>{{ details.scope }}</span>
          </div>
          <div class="flex gap-2">
            <span class="text-muted w-24 shrink-0">Interna</span><span>{{ details.internal ? 'sim' : 'não' }}</span>
          </div>
          <div class="flex gap-2">
            <span class="text-muted w-24 shrink-0">Subnet</span>
            <span class="font-mono">{{ details.subnet || '—' }}</span>
          </div>
          <div class="flex gap-2">
            <span class="text-muted w-24 shrink-0">Gateway</span>
            <span class="font-mono">{{ details.gateway || '—' }}</span>
          </div>

          <div>
            <div class="flex items-center justify-between mb-1">
              <span class="font-medium text-highlighted">Containers conectados</span>
              <UButton icon="i-lucide-plus" size="xs" color="neutral" variant="subtle" @click="openConnect">
                Conectar
              </UButton>
            </div>
            <div v-if="details.containers.length" class="space-y-1">
              <div
                v-for="m in details.containers"
                :key="m.name"
                class="flex items-center gap-2 rounded-md border border-default p-2"
              >
                <div class="min-w-0">
                  <p class="font-medium truncate">{{ m.name }}</p>
                  <p class="text-xs text-muted font-mono">{{ m.ipv4 || '—' }} · {{ m.mac || '—' }}</p>
                </div>
                <UButton
                  icon="i-lucide-unplug"
                  color="error"
                  variant="ghost"
                  size="xs"
                  class="ml-auto"
                  aria-label="Desconectar"
                  @click="onDisconnect(m.name)"
                />
              </div>
            </div>
            <p v-else class="text-muted">Nenhum.</p>
          </div>
        </div>
      </template>
    </USlideover>
  </UCard>
</template>
