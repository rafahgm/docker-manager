<script setup lang="ts">
import type { DropdownMenuItem, TableColumn } from '@nuxt/ui'
import type { HistoryLayer, ImageInfo, ImageSearchResult, PortMapping, VolumeMapping } from '../composables/useDocker'

const emit = defineEmits<{ ran: [] }>()

const docker = useDocker()
const toast = useToast()

const images = ref<ImageInfo[]>([])
const loading = ref(false)
const error = ref('')
const search = ref('')

// Remove confirmation (with optional force).
const confirmOpen = ref(false)
const pending = ref<ImageInfo | null>(null)
const forceRemove = ref(false)

// Prune confirmation.
const pruneOpen = ref(false)
const pruneAll = ref(false)

async function refresh() {
  error.value = ''
  loading.value = true
  try {
    images.value = await docker.listImages()
  } catch (e) {
    error.value = String(e)
  } finally {
    loading.value = false
  }
}

onMounted(refresh)

const filtered = computed(() => {
  const q = search.value.trim().toLowerCase()
  if (!q) return images.value
  return images.value.filter(
    (i) => i.repoTags.some((t) => t.toLowerCase().includes(q)) || i.id.includes(q),
  )
})

function tagsLabel(i: ImageInfo) {
  const tags = i.repoTags.filter((t) => t !== '<none>:<none>')
  return tags.length ? tags.join(', ') : '<none>'
}

function askRemove(i: ImageInfo) {
  pending.value = i
  forceRemove.value = false
  confirmOpen.value = true
}

async function onConfirmRemove() {
  const i = pending.value
  confirmOpen.value = false
  if (!i) return
  try {
    await docker.removeImage(i.id, forceRemove.value)
    toast.add({ title: 'Imagem removida', color: 'success' })
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha ao remover', description: String(e), color: 'error' })
  }
  pending.value = null
}

// --- Pull (com busca no Docker Hub) ---

const pullOpen = ref(false)
const pullRef = ref('')
const pulling = ref(false)
const pullStatus = ref('')
const pullError = ref('')

const searchTerm = ref('')
const searchResults = ref<ImageSearchResult[]>([])
const searching = ref(false)

function openPull() {
  pullRef.value = ''
  pullStatus.value = ''
  pullError.value = ''
  searchTerm.value = ''
  searchResults.value = []
  pullOpen.value = true
}

async function runSearch() {
  const term = searchTerm.value.trim()
  if (!term) return
  searching.value = true
  try {
    searchResults.value = await docker.searchImages(term)
  } catch (e) {
    toast.add({ title: 'Falha na busca', description: String(e), color: 'error' })
  } finally {
    searching.value = false
  }
}

function pickResult(name: string) {
  pullRef.value = name
  searchResults.value = []
}

// Split a ref into repo + tag, leaving registry ports (host:port/img) intact.
function parseRef(ref: string): [string, string] {
  const colon = ref.lastIndexOf(':')
  if (colon > ref.lastIndexOf('/')) return [ref.slice(0, colon), ref.slice(colon + 1)]
  return [ref, 'latest']
}

async function runPull() {
  const [image, tag] = parseRef(pullRef.value.trim())
  if (!image) return
  pulling.value = true
  pullError.value = ''
  pullStatus.value = ''
  try {
    await docker.pullImage(image, tag, (p) => {
      pullStatus.value = p.progress ? `${p.status} ${p.progress}` : p.status
    })
    toast.add({ title: 'Pull concluído', description: `${image}:${tag}`, color: 'success' })
    pullOpen.value = false
    await refresh()
  } catch (e) {
    pullError.value = String(e)
  } finally {
    pulling.value = false
  }
}

async function onConfirmPrune() {
  pruneOpen.value = false
  try {
    const res = await docker.pruneImages(!pruneAll.value)
    toast.add({
      title: 'Prune concluído',
      description: `${res.deleted} imagens · ${formatBytes(res.spaceReclaimed)} liberados`,
      color: 'success',
    })
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha no prune', description: String(e), color: 'error' })
  }
}

// --- Histórico de camadas ---

const historyOpen = ref(false)
const historyName = ref('')
const historyLayers = ref<HistoryLayer[]>([])
const historyLoading = ref(false)
const historyError = ref('')

async function openHistory(i: ImageInfo) {
  historyName.value = tagsLabel(i)
  historyLayers.value = []
  historyError.value = ''
  historyLoading.value = true
  historyOpen.value = true
  try {
    historyLayers.value = await docker.imageHistory(i.id)
  } catch (e) {
    historyError.value = String(e)
  } finally {
    historyLoading.value = false
  }
}

// --- Adicionar tag ---

const tagOpen = ref(false)
const tagTarget = ref<ImageInfo | null>(null)
const tagRepo = ref('')
const tagTag = ref('latest')

function openTag(i: ImageInfo) {
  tagTarget.value = i
  tagRepo.value = ''
  tagTag.value = 'latest'
  tagOpen.value = true
}

async function onConfirmTag() {
  const i = tagTarget.value
  if (!i || !tagRepo.value.trim()) return
  tagOpen.value = false
  try {
    await docker.tagImage(i.id, tagRepo.value.trim(), tagTag.value.trim() || 'latest')
    toast.add({ title: 'Tag adicionada', color: 'success' })
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha ao adicionar tag', description: String(e), color: 'error' })
  }
  tagTarget.value = null
}

// --- Run container a partir da imagem ---

const runOpen = ref(false)
const runImage = ref('')
const runName = ref('')
const runPorts = ref<PortMapping[]>([])
const runEnv = ref('')
const runVolumes = ref<VolumeMapping[]>([])
const runNetwork = ref('')
const runRestart = ref('no')
const running = ref(false)
const runError = ref('')

const restartOptions = [
  { label: 'no', value: 'no' },
  { label: 'always', value: 'always' },
  { label: 'unless-stopped', value: 'unless-stopped' },
  { label: 'on-failure', value: 'on-failure' },
]

function openRun(i: ImageInfo) {
  runImage.value = tagsLabel(i) !== '<none>' ? tagsLabel(i).split(', ')[0]! : i.id
  runName.value = ''
  runPorts.value = []
  runEnv.value = ''
  runVolumes.value = []
  runNetwork.value = ''
  runRestart.value = 'no'
  runError.value = ''
  runOpen.value = true
}

async function submitRun() {
  running.value = true
  runError.value = ''
  try {
    const id = await docker.runContainer({
      image: runImage.value.trim(),
      name: runName.value.trim() || null,
      ports: runPorts.value.filter((p) => p.host && p.container),
      env: runEnv.value.split('\n').map((l) => l.trim()).filter(Boolean),
      volumes: runVolumes.value.filter((v) => v.host && v.container),
      network: runNetwork.value.trim() || null,
      restartPolicy: runRestart.value,
    })
    toast.add({ title: 'Container criado', description: id.slice(0, 12), color: 'success' })
    runOpen.value = false
    emit('ran')
  } catch (e) {
    runError.value = String(e)
  } finally {
    running.value = false
  }
}

function rowActions(i: ImageInfo): DropdownMenuItem[][] {
  return [
    [
      { label: 'Run', icon: 'i-lucide-play', onSelect: () => openRun(i) },
      { label: 'Histórico', icon: 'i-lucide-layers', onSelect: () => openHistory(i) },
      { label: 'Adicionar tag', icon: 'i-lucide-tag', onSelect: () => openTag(i) },
    ],
    [{ label: 'Remover', icon: 'i-lucide-trash-2', color: 'error', onSelect: () => askRemove(i) }],
  ]
}

const columns: TableColumn<ImageInfo>[] = [
  { id: 'repo', header: 'Repositório:tag' },
  { id: 'id', header: 'ID' },
  { id: 'size', header: 'Tamanho' },
  { id: 'containers', header: 'Em uso' },
  { id: 'actions', header: '' },
]
</script>

<template>
  <UCard>
    <div class="flex gap-2 mb-3 flex-wrap">
      <UInput
        v-model="search"
        icon="i-lucide-search"
        placeholder="Buscar imagem"
        class="flex-1 min-w-56"
      />
      <UButton icon="i-lucide-download" color="primary" @click="openPull">
        Pull
      </UButton>
      <UButton icon="i-lucide-refresh-cw" color="neutral" variant="subtle" :loading="loading" @click="refresh">
        Atualizar
      </UButton>
      <UButton icon="i-lucide-trash-2" color="neutral" variant="subtle" @click="pruneOpen = true">
        Prune
      </UButton>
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
      <template #repo-cell="{ row }">
        <span class="font-mono text-xs break-all">{{ tagsLabel(row.original) }}</span>
      </template>
      <template #id-cell="{ row }">
        <code class="text-xs text-muted">{{ shortId(row.original.id) }}</code>
      </template>
      <template #size-cell="{ row }">
        <span class="tabular-nums">{{ formatBytes(row.original.size) }}</span>
      </template>
      <template #containers-cell="{ row }">
        <UBadge
          v-if="row.original.containers > 0"
          color="warning"
          variant="subtle"
        >{{ row.original.containers }}</UBadge>
        <span v-else class="text-muted">—</span>
      </template>
      <template #actions-cell="{ row }">
        <div class="flex justify-end">
          <UDropdownMenu :items="rowActions(row.original)" :content="{ align: 'end' }">
            <UButton
              icon="i-lucide-ellipsis-vertical"
              color="neutral"
              variant="ghost"
              size="sm"
              aria-label="Ações"
            />
          </UDropdownMenu>
        </div>
      </template>
      <template #empty>
        <span class="text-muted">Nenhuma imagem encontrada.</span>
      </template>
    </UTable>

    <UModal v-model:open="confirmOpen" title="Remover imagem">
      <template #body>
        <p class="text-sm text-muted mb-3">
          Remover <strong class="text-highlighted">{{ pending ? tagsLabel(pending) : '' }}</strong>?
        </p>
        <USwitch v-model="forceRemove" label="Forçar (mesmo se em uso ou com múltiplas tags)" />
      </template>
      <template #footer>
        <div class="flex justify-end gap-2 w-full">
          <UButton color="neutral" variant="subtle" @click="confirmOpen = false">Cancelar</UButton>
          <UButton color="error" @click="onConfirmRemove">Remover</UButton>
        </div>
      </template>
    </UModal>

    <UModal v-model:open="pullOpen" title="Pull de imagem" :ui="{ content: 'max-w-xl' }">
      <template #body>
        <div class="space-y-3">
          <UFormField label="Imagem" hint="ex.: nginx:latest">
            <UInput v-model="pullRef" placeholder="nginx:latest" class="w-full font-mono" />
          </UFormField>

          <div>
            <p class="text-sm text-muted mb-1">Buscar no Docker Hub</p>
            <div class="flex gap-2">
              <UInput
                v-model="searchTerm"
                icon="i-lucide-search"
                placeholder="Termo"
                class="flex-1"
                @keydown.enter="runSearch"
              />
              <UButton color="neutral" variant="subtle" :loading="searching" @click="runSearch">
                Buscar
              </UButton>
            </div>
            <div v-if="searchResults.length" class="mt-2 max-h-48 overflow-y-auto border border-default rounded-md divide-y divide-default">
              <button
                v-for="r in searchResults"
                :key="r.name"
                type="button"
                class="w-full text-left px-2 py-1.5 hover:bg-elevated"
                @click="pickResult(r.name)"
              >
                <div class="flex items-center gap-2">
                  <span class="font-mono text-sm">{{ r.name }}</span>
                  <UBadge v-if="r.official" color="primary" variant="subtle" size="sm">oficial</UBadge>
                  <span class="text-xs text-muted ml-auto">★ {{ r.stars }}</span>
                </div>
                <p v-if="r.description" class="text-xs text-muted truncate">{{ r.description }}</p>
              </button>
            </div>
          </div>

          <UAlert
            v-if="pullError"
            color="error"
            variant="subtle"
            icon="i-lucide-triangle-alert"
            :description="pullError"
          />
          <p v-if="pulling" class="text-xs font-mono text-muted truncate">{{ pullStatus || 'Iniciando…' }}</p>
        </div>
      </template>
      <template #footer>
        <div class="flex justify-end gap-2 w-full">
          <UButton color="neutral" variant="subtle" :disabled="pulling" @click="pullOpen = false">
            Cancelar
          </UButton>
          <UButton :loading="pulling" :disabled="!pullRef.trim()" icon="i-lucide-download" @click="runPull">
            Pull
          </UButton>
        </div>
      </template>
    </UModal>

    <UModal v-model:open="pruneOpen" title="Prune de imagens">
      <template #body>
        <p class="text-sm text-muted mb-3">
          Remove imagens não utilizadas. Esta ação não pode ser desfeita.
        </p>
        <USwitch v-model="pruneAll" label="Incluir todas as não usadas (não só dangling)" />
      </template>
      <template #footer>
        <div class="flex justify-end gap-2 w-full">
          <UButton color="neutral" variant="subtle" @click="pruneOpen = false">Cancelar</UButton>
          <UButton color="error" @click="onConfirmPrune">Prune</UButton>
        </div>
      </template>
    </UModal>

    <UModal v-model:open="tagOpen" title="Adicionar tag">
      <template #body>
        <div class="flex gap-2">
          <UFormField label="Repositório" class="flex-1">
            <UInput v-model="tagRepo" placeholder="meu-app" class="w-full font-mono" />
          </UFormField>
          <UFormField label="Tag" class="w-32">
            <UInput v-model="tagTag" placeholder="latest" class="w-full font-mono" />
          </UFormField>
        </div>
      </template>
      <template #footer>
        <div class="flex justify-end gap-2 w-full">
          <UButton color="neutral" variant="subtle" @click="tagOpen = false">Cancelar</UButton>
          <UButton :disabled="!tagRepo.trim()" @click="onConfirmTag">Adicionar</UButton>
        </div>
      </template>
    </UModal>

    <USlideover v-model:open="runOpen" :title="`Run — ${runImage}`" :ui="{ content: 'max-w-xl' }">
      <template #body>
        <div class="space-y-4 text-sm">
          <UFormField label="Imagem">
            <UInput v-model="runImage" class="w-full font-mono" />
          </UFormField>
          <UFormField label="Nome do container" hint="opcional">
            <UInput v-model="runName" placeholder="(auto)" class="w-full" />
          </UFormField>

          <div>
            <div class="flex items-center justify-between mb-1">
              <span class="font-medium text-highlighted">Portas</span>
              <UButton
                icon="i-lucide-plus"
                size="xs"
                color="neutral"
                variant="subtle"
                @click="runPorts.push({ host: '', container: '', proto: 'tcp' })"
              >
                Adicionar
              </UButton>
            </div>
            <div v-for="(p, i) in runPorts" :key="i" class="flex gap-2 mb-1">
              <UInput v-model="p.host" placeholder="host" class="flex-1" />
              <span class="self-center text-muted">:</span>
              <UInput v-model="p.container" placeholder="container" class="flex-1" />
              <USelect v-model="p.proto" :items="['tcp', 'udp']" class="w-20" />
              <UButton icon="i-lucide-x" size="xs" color="neutral" variant="ghost" @click="runPorts.splice(i, 1)" />
            </div>
          </div>

          <div>
            <div class="flex items-center justify-between mb-1">
              <span class="font-medium text-highlighted">Volumes</span>
              <UButton
                icon="i-lucide-plus"
                size="xs"
                color="neutral"
                variant="subtle"
                @click="runVolumes.push({ host: '', container: '' })"
              >
                Adicionar
              </UButton>
            </div>
            <div v-for="(v, i) in runVolumes" :key="i" class="flex gap-2 mb-1">
              <UInput v-model="v.host" placeholder="/host/path" class="flex-1 font-mono" />
              <span class="self-center text-muted">:</span>
              <UInput v-model="v.container" placeholder="/container/path" class="flex-1 font-mono" />
              <UButton icon="i-lucide-x" size="xs" color="neutral" variant="ghost" @click="runVolumes.splice(i, 1)" />
            </div>
          </div>

          <UFormField label="Variáveis de ambiente" hint="uma KEY=VALOR por linha">
            <UTextarea v-model="runEnv" :rows="3" placeholder="KEY=valor" class="w-full font-mono" />
          </UFormField>

          <div class="flex gap-2">
            <UFormField label="Network" class="flex-1">
              <UInput v-model="runNetwork" placeholder="(default)" class="w-full font-mono" />
            </UFormField>
            <UFormField label="Restart policy" class="w-44">
              <USelect v-model="runRestart" :items="restartOptions" class="w-full" />
            </UFormField>
          </div>

          <UAlert
            v-if="runError"
            color="error"
            variant="subtle"
            icon="i-lucide-triangle-alert"
            :description="runError"
          />
        </div>
      </template>
      <template #footer>
        <div class="flex justify-end gap-2 w-full">
          <UButton color="neutral" variant="subtle" :disabled="running" @click="runOpen = false">
            Cancelar
          </UButton>
          <UButton :loading="running" :disabled="!runImage.trim()" icon="i-lucide-play" @click="submitRun">
            Run
          </UButton>
        </div>
      </template>
    </USlideover>

    <USlideover v-model:open="historyOpen" :title="`Histórico — ${historyName}`" :ui="{ content: 'max-w-2xl' }">
      <template #body>
        <div v-if="historyLoading" class="flex items-center gap-2 text-muted">
          <UIcon name="i-lucide-loader-circle" class="animate-spin" /> Carregando…
        </div>
        <UAlert
          v-else-if="historyError"
          color="error"
          variant="subtle"
          icon="i-lucide-triangle-alert"
          :description="historyError"
        />
        <div v-else class="space-y-2">
          <div
            v-for="(l, i) in historyLayers"
            :key="i"
            class="rounded-md border border-default p-2 text-xs"
          >
            <div class="flex items-center justify-between gap-2 mb-1">
              <span class="text-muted">{{ shortId(l.id) || '(missing)' }}</span>
              <span class="tabular-nums text-muted">{{ formatBytes(l.size) }}</span>
            </div>
            <p class="font-mono break-all whitespace-pre-wrap">{{ l.createdBy || l.comment || '—' }}</p>
            <div v-if="l.tags.length" class="flex flex-wrap gap-1 mt-1">
              <UBadge v-for="t in l.tags" :key="t" color="neutral" variant="subtle" class="font-mono">{{ t }}</UBadge>
            </div>
          </div>
        </div>
      </template>
    </USlideover>
  </UCard>
</template>
