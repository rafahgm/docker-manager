<script setup lang="ts">
import type { TableColumn } from '@nuxt/ui'
import type { VolumeInfo } from '../composables/useDocker'

const docker = useDocker()
const toast = useToast()

const volumes = ref<VolumeInfo[]>([])
const loading = ref(false)
const error = ref('')
const search = ref('')

async function refresh() {
  error.value = ''
  loading.value = true
  try {
    volumes.value = await docker.listVolumes()
  } catch (e) {
    error.value = String(e)
  } finally {
    loading.value = false
  }
}

onMounted(refresh)

const filtered = computed(() => {
  const q = search.value.trim().toLowerCase()
  if (!q) return volumes.value
  return volumes.value.filter((v) => v.name.toLowerCase().includes(q))
})

// Create
const createOpen = ref(false)
const newName = ref('')
const newDriver = ref('local')

async function onCreate() {
  if (!newName.value.trim()) return
  createOpen.value = false
  try {
    await docker.createVolume(newName.value.trim(), newDriver.value.trim() || 'local')
    toast.add({ title: 'Volume criado', color: 'success' })
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha ao criar', description: String(e), color: 'error' })
  }
  newName.value = ''
}

// Remove
const confirmOpen = ref(false)
const pending = ref<VolumeInfo | null>(null)
const forceRemove = ref(false)

function askRemove(v: VolumeInfo) {
  pending.value = v
  forceRemove.value = false
  confirmOpen.value = true
}

async function onConfirmRemove() {
  const v = pending.value
  confirmOpen.value = false
  if (!v) return
  try {
    await docker.removeVolume(v.name, forceRemove.value)
    toast.add({ title: 'Volume removido', color: 'success' })
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha ao remover', description: String(e), color: 'error' })
  }
  pending.value = null
}

async function onPrune() {
  try {
    const res = await docker.pruneVolumes()
    toast.add({
      title: 'Prune concluído',
      description: `${res.deleted} volumes · ${formatBytes(res.spaceReclaimed)} liberados`,
      color: 'success',
    })
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha no prune', description: String(e), color: 'error' })
  }
}

// Details (mountpoint + containers using)
const detailsOpen = ref(false)
const detailsVol = ref<VolumeInfo | null>(null)
const usedBy = ref<string[]>([])
const detailsLoading = ref(false)

async function openDetails(v: VolumeInfo) {
  detailsVol.value = v
  usedBy.value = []
  detailsLoading.value = true
  detailsOpen.value = true
  try {
    usedBy.value = await docker.volumeContainers(v.name)
  } catch {
    usedBy.value = []
  } finally {
    detailsLoading.value = false
  }
}

const columns: TableColumn<VolumeInfo>[] = [
  { id: 'name', header: 'Nome' },
  { id: 'driver', header: 'Driver' },
  { id: 'mountpoint', header: 'Mountpoint' },
  { id: 'actions', header: '' },
]
</script>

<template>
  <UCard>
    <div class="flex gap-2 mb-3 flex-wrap">
      <UInput v-model="search" icon="i-lucide-search" placeholder="Buscar volume" class="flex-1 min-w-56" />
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
        <button type="button" class="font-mono text-xs break-all text-primary hover:underline" @click="openDetails(row.original)">
          {{ row.original.name }}
        </button>
      </template>
      <template #driver-cell="{ row }">{{ row.original.driver }}</template>
      <template #mountpoint-cell="{ row }">
        <span class="font-mono text-xs text-muted break-all">{{ row.original.mountpoint }}</span>
      </template>
      <template #actions-cell="{ row }">
        <div class="flex justify-end">
          <UButton
            icon="i-lucide-trash-2"
            color="error"
            variant="ghost"
            size="sm"
            aria-label="Remover"
            @click="askRemove(row.original)"
          />
        </div>
      </template>
      <template #empty>
        <span class="text-muted">Nenhum volume encontrado.</span>
      </template>
    </UTable>

    <UModal v-model:open="createOpen" title="Criar volume">
      <template #body>
        <div class="flex gap-2">
          <UFormField label="Nome" class="flex-1">
            <UInput v-model="newName" placeholder="meu-volume" class="w-full font-mono" />
          </UFormField>
          <UFormField label="Driver" class="w-32">
            <UInput v-model="newDriver" placeholder="local" class="w-full" />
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

    <UModal v-model:open="confirmOpen" title="Remover volume">
      <template #body>
        <p class="text-sm text-muted mb-3">
          Remover <strong class="text-highlighted">{{ pending?.name }}</strong>? Os dados serão perdidos.
        </p>
        <USwitch v-model="forceRemove" label="Forçar" />
      </template>
      <template #footer>
        <div class="flex justify-end gap-2 w-full">
          <UButton color="neutral" variant="subtle" @click="confirmOpen = false">Cancelar</UButton>
          <UButton color="error" @click="onConfirmRemove">Remover</UButton>
        </div>
      </template>
    </UModal>

    <USlideover v-model:open="detailsOpen" :title="detailsVol?.name" :ui="{ content: 'max-w-xl' }">
      <template #body>
        <div v-if="detailsVol" class="space-y-3 text-sm">
          <div class="flex gap-2">
            <span class="text-muted w-28 shrink-0">Driver</span><span>{{ detailsVol.driver }}</span>
          </div>
          <div class="flex gap-2">
            <span class="text-muted w-28 shrink-0">Escopo</span><span>{{ detailsVol.scope }}</span>
          </div>
          <div class="flex gap-2">
            <span class="text-muted w-28 shrink-0">Mountpoint</span>
            <span class="font-mono break-all">{{ detailsVol.mountpoint }}</span>
          </div>
          <div class="flex gap-2">
            <span class="text-muted w-28 shrink-0">Criado</span><span>{{ detailsVol.createdAt || '—' }}</span>
          </div>
          <div>
            <p class="font-medium text-highlighted mb-1">Containers usando</p>
            <div v-if="detailsLoading" class="text-muted">Carregando…</div>
            <div v-else-if="usedBy.length" class="flex flex-wrap gap-1">
              <UBadge v-for="c in usedBy" :key="c" color="warning" variant="subtle">{{ c }}</UBadge>
            </div>
            <p v-else class="text-muted">Nenhum.</p>
          </div>
        </div>
      </template>
    </USlideover>
  </UCard>
</template>
