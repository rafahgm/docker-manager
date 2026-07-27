<script setup lang="ts">
import type { LogChunk, StackInfo } from '../composables/useDocker'

const docker = useDocker()
const toast = useToast()

// --- Grupos de stacks (orquestração multi-projeto) ---
interface GroupMember {
  project: string
  workingDir: string
  configFiles: string[]
}
interface ComposeGroup {
  name: string
  members: GroupMember[]
}

const groups = ref<ComposeGroup[]>([])
const groupBusy = ref<string | null>(null)

function loadGroups() {
  try {
    const raw = localStorage.getItem('dm.composeGroups')
    if (raw) groups.value = JSON.parse(raw)
  } catch {
    /* ignore */
  }
}
watch(
  groups,
  (v) => {
    try {
      localStorage.setItem('dm.composeGroups', JSON.stringify(v))
    } catch {
      /* ignore */
    }
  },
  { deep: true },
)

// Aggregate running/total across a group's members, using discovered stacks.
function groupStatus(g: ComposeGroup) {
  let running = 0
  let total = 0
  for (const m of g.members) {
    const st = stacks.value.find((s) => s.project === m.project)
    if (st) {
      running += st.services.filter((sv) => sv.state === 'running').length
      total += st.services.length
    }
  }
  return { running, total }
}

// Create group
const groupCreateOpen = ref(false)
const groupName = ref('')
function createGroup() {
  const name = groupName.value.trim()
  if (!name || groups.value.some((g) => g.name === name)) return
  groups.value.push({ name, members: [] })
  groupCreateOpen.value = false
  groupName.value = ''
}
function deleteGroup(g: ComposeGroup) {
  groups.value = groups.value.filter((x) => x.name !== g.name)
}

// Add member
const memberOpen = ref(false)
const memberGroup = ref<ComposeGroup | null>(null)
const memberStack = ref('')

function openAddMember(g: ComposeGroup) {
  memberGroup.value = g
  memberStack.value = ''
  memberOpen.value = true
}
const availableStacks = computed(() =>
  stacks.value
    .filter((s) => !memberGroup.value?.members.some((m) => m.project === s.project))
    .map((s) => ({ label: s.project, value: s.project })),
)

function addMemberFromStack() {
  const g = memberGroup.value
  const st = stacks.value.find((s) => s.project === memberStack.value)
  if (!g || !st) return
  g.members.push({ project: st.project, workingDir: st.workingDir, configFiles: st.configFiles })
  memberOpen.value = false
}

async function addMemberFromFile() {
  const g = memberGroup.value
  if (!g) return
  try {
    const picked = await docker.pickComposeFile()
    if (!picked) return
    const project = await docker.composeProjectName(picked.workingDir, [picked.configFile])
    if (g.members.some((m) => m.project === project)) {
      toast.add({ title: 'Projeto já está no grupo', color: 'warning' })
      return
    }
    g.members.push({ project, workingDir: picked.workingDir, configFiles: [picked.configFile] })
    memberOpen.value = false
    toast.add({ title: `Adicionado: ${project}`, color: 'success' })
  } catch (e) {
    toast.add({ title: 'Falha ao adicionar arquivo', description: String(e), color: 'error' })
  }
}

function removeMember(g: ComposeGroup, i: number) {
  g.members.splice(i, 1)
}
function moveMember(g: ComposeGroup, i: number, dir: -1 | 1) {
  const j = i + dir
  if (j < 0 || j >= g.members.length) return
  const [m] = g.members.splice(i, 1)
  g.members.splice(j, 0, m!)
}

// Group actions (respeitam a ordem dos membros; down em ordem reversa).
async function groupUp(g: ComposeGroup) {
  groupBusy.value = g.name
  try {
    for (const m of g.members) {
      await docker.composeUp(m.project, m.workingDir, m.configFiles)
    }
    toast.add({ title: `${g.name}: up concluído`, color: 'success' })
    await refresh()
  } catch (e) {
    toast.add({ title: `Falha no up de ${g.name}`, description: String(e), color: 'error' })
  } finally {
    groupBusy.value = null
  }
}
async function groupDown(g: ComposeGroup) {
  groupBusy.value = g.name
  try {
    for (const m of [...g.members].reverse()) {
      await docker.composeDown(m.project, m.workingDir, m.configFiles)
    }
    toast.add({ title: `${g.name}: down concluído`, color: 'success' })
    await refresh()
  } catch (e) {
    toast.add({ title: `Falha no down de ${g.name}`, description: String(e), color: 'error' })
  } finally {
    groupBusy.value = null
  }
}
async function groupLifecycle(g: ComposeGroup, action: 'start' | 'stop' | 'restart') {
  groupBusy.value = g.name
  const ordered = action === 'stop' ? [...g.members].reverse() : g.members
  try {
    for (const m of ordered) {
      await docker.stackLifecycle(m.project, action)
    }
    toast.add({ title: `${g.name}: ${action} concluído`, color: 'success' })
    await refresh()
  } catch (e) {
    toast.add({ title: `Falha em ${g.name}`, description: String(e), color: 'error' })
  } finally {
    groupBusy.value = null
  }
}
function groupLogs(g: ComposeGroup) {
  openLogsFor(g.name, g.members.map((m) => m.project))
}

const stacks = ref<StackInfo[]>([])
const loading = ref(false)
const error = ref('')
const busy = ref<string | null>(null)

async function refresh() {
  error.value = ''
  loading.value = true
  try {
    stacks.value = await docker.listStacks()
  } catch (e) {
    error.value = String(e)
  } finally {
    loading.value = false
  }
}

onMounted(() => {
  loadGroups()
  refresh()
})

function stateColor(state: string): 'success' | 'warning' | 'neutral' {
  if (state === 'running') return 'success'
  if (state === 'paused') return 'warning'
  return 'neutral'
}

function runningCount(s: StackInfo) {
  return s.services.filter((sv) => sv.state === 'running').length
}

async function lifecycle(s: StackInfo, action: 'start' | 'stop' | 'restart') {
  busy.value = s.project
  try {
    await docker.stackLifecycle(s.project, action)
    toast.add({ title: `${s.project}: ${action} concluído`, color: 'success' })
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha na ação', description: String(e), color: 'error' })
  } finally {
    busy.value = null
  }
}

async function composeUp(s: StackInfo) {
  busy.value = s.project
  try {
    await docker.composeUp(s.project, s.workingDir, s.configFiles)
    toast.add({ title: `${s.project}: up concluído`, color: 'success' })
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha no up', description: String(e), color: 'error' })
  } finally {
    busy.value = null
  }
}

// Aggregated logs.
const logsOpen = ref(false)
const logsProject = ref('')
const logLines = ref<LogChunk[]>([])
const logSearch = ref('')
const logBox = ref<HTMLElement | null>(null)

const filteredLogLines = computed(() => {
  const q = logSearch.value.trim().toLowerCase()
  if (!q) return logLines.value
  return logLines.value.filter((l) => l.text.toLowerCase().includes(q))
})

function appendChunk(chunk: LogChunk) {
  for (const line of chunk.text.split('\n')) {
    if (line.length) logLines.value.push({ stream: chunk.stream, text: line })
  }
  if (logLines.value.length > 5000) logLines.value.splice(0, logLines.value.length - 5000)
}

async function openLogsFor(title: string, projects: string[]) {
  logsProject.value = title
  logLines.value = []
  logsOpen.value = true
  await docker.streamStackLogs(projects, appendChunk)
}

watch(logsOpen, (open) => {
  if (!open) docker.stopStackLogs()
})

watch(
  () => logLines.value.length,
  async () => {
    await nextTick()
    if (logBox.value) logBox.value.scrollTop = logBox.value.scrollHeight
  },
)

onBeforeUnmount(() => {
  if (logsOpen.value) docker.stopStackLogs()
})

// Down confirmation.
const downOpen = ref(false)
const downTarget = ref<StackInfo | null>(null)

function askDown(s: StackInfo) {
  downTarget.value = s
  downOpen.value = true
}

async function onConfirmDown() {
  const s = downTarget.value
  downOpen.value = false
  if (!s) return
  busy.value = s.project
  try {
    await docker.composeDown(s.project, s.workingDir, s.configFiles)
    toast.add({ title: `${s.project}: down concluído`, color: 'success' })
    await refresh()
  } catch (e) {
    toast.add({ title: 'Falha no down', description: String(e), color: 'error' })
  } finally {
    busy.value = null
    downTarget.value = null
  }
}
</script>

<template>
  <div class="space-y-3">
    <div class="flex items-center gap-2">
      <UButton icon="i-lucide-refresh-cw" color="neutral" variant="subtle" :loading="loading" @click="refresh">
        Atualizar
      </UButton>
      <span class="text-sm text-muted">{{ stacks.length }} stack(s)</span>
      <UButton class="ml-auto" icon="i-lucide-plus" color="primary" variant="subtle" @click="groupCreateOpen = true">
        Novo grupo
      </UButton>
    </div>

    <UAlert
      v-if="error"
      color="error"
      variant="subtle"
      icon="i-lucide-triangle-alert"
      :description="error"
    />

    <!-- Grupos -->
    <UCard v-for="g in groups" :key="`group-${g.name}`" class="border-primary/30">
      <div class="flex items-center gap-2 flex-wrap mb-3">
        <UIcon name="i-lucide-boxes" class="text-primary" />
        <span class="font-semibold">{{ g.name }}</span>
        <UBadge color="primary" variant="subtle">grupo</UBadge>
        <UBadge color="neutral" variant="subtle">
          {{ groupStatus(g).running }}/{{ groupStatus(g).total }} rodando · {{ g.members.length }} projeto(s)
        </UBadge>
        <div class="ml-auto flex gap-1">
          <UButton size="xs" icon="i-lucide-play" color="neutral" variant="subtle" :loading="groupBusy === g.name" @click="groupLifecycle(g, 'start')">Start</UButton>
          <UButton size="xs" icon="i-lucide-square" color="neutral" variant="subtle" :loading="groupBusy === g.name" @click="groupLifecycle(g, 'stop')">Stop</UButton>
          <UButton size="xs" icon="i-lucide-rotate-cw" color="neutral" variant="subtle" :loading="groupBusy === g.name" @click="groupLifecycle(g, 'restart')">Restart</UButton>
          <UButton size="xs" icon="i-lucide-scroll-text" color="neutral" variant="subtle" :disabled="!g.members.length" @click="groupLogs(g)">Logs</UButton>
          <UButton size="xs" icon="i-lucide-arrow-up-circle" color="primary" variant="subtle" :loading="groupBusy === g.name" :disabled="!g.members.length" @click="groupUp(g)">Up</UButton>
          <UButton size="xs" icon="i-lucide-arrow-down-circle" color="error" variant="subtle" :loading="groupBusy === g.name" :disabled="!g.members.length" @click="groupDown(g)">Down</UButton>
        </div>
      </div>

      <div class="border border-default rounded-md divide-y divide-default">
        <div v-for="(m, i) in g.members" :key="m.project" class="flex items-center gap-2 px-2 py-1.5 text-sm">
          <span class="text-xs text-muted w-5 shrink-0">{{ i + 1 }}.</span>
          <span class="font-medium">{{ m.project }}</span>
          <span class="text-xs text-muted font-mono truncate">{{ m.configFiles.join(', ') }}</span>
          <div class="ml-auto flex gap-0.5">
            <UButton size="xs" icon="i-lucide-arrow-up" color="neutral" variant="ghost" :disabled="i === 0" aria-label="Subir" @click="moveMember(g, i, -1)" />
            <UButton size="xs" icon="i-lucide-arrow-down" color="neutral" variant="ghost" :disabled="i === g.members.length - 1" aria-label="Descer" @click="moveMember(g, i, 1)" />
            <UButton size="xs" icon="i-lucide-x" color="error" variant="ghost" aria-label="Remover" @click="removeMember(g, i)" />
          </div>
        </div>
        <p v-if="!g.members.length" class="px-2 py-2 text-xs text-muted">Sem projetos. Adicione um abaixo.</p>
      </div>

      <div class="flex gap-2 mt-2">
        <UButton size="xs" icon="i-lucide-plus" color="neutral" variant="subtle" @click="openAddMember(g)">Adicionar projeto</UButton>
        <UButton size="xs" icon="i-lucide-trash-2" color="error" variant="ghost" class="ml-auto" @click="deleteGroup(g)">Excluir grupo</UButton>
      </div>
    </UCard>

    <UCard v-for="s in stacks" :key="s.project">
      <div class="flex items-center gap-2 flex-wrap mb-3">
        <UIcon name="i-lucide-layers-3" class="text-primary" />
        <span class="font-semibold">{{ s.project }}</span>
        <UBadge color="neutral" variant="subtle">
          {{ runningCount(s) }}/{{ s.services.length }} rodando
        </UBadge>
        <div class="ml-auto flex gap-1">
          <UButton
            size="xs" icon="i-lucide-play" color="neutral" variant="subtle"
            :loading="busy === s.project" @click="lifecycle(s, 'start')"
          >Start</UButton>
          <UButton
            size="xs" icon="i-lucide-square" color="neutral" variant="subtle"
            :loading="busy === s.project" @click="lifecycle(s, 'stop')"
          >Stop</UButton>
          <UButton
            size="xs" icon="i-lucide-rotate-cw" color="neutral" variant="subtle"
            :loading="busy === s.project" @click="lifecycle(s, 'restart')"
          >Restart</UButton>
          <UButton
            size="xs" icon="i-lucide-scroll-text" color="neutral" variant="subtle"
            @click="openLogsFor(s.project, [s.project])"
          >Logs</UButton>
          <UButton
            size="xs" icon="i-lucide-arrow-up-circle" color="primary" variant="subtle"
            :loading="busy === s.project" @click="composeUp(s)"
          >Up</UButton>
          <UButton
            size="xs" icon="i-lucide-arrow-down-circle" color="error" variant="subtle"
            :loading="busy === s.project" @click="askDown(s)"
          >Down</UButton>
        </div>
      </div>

      <p v-if="s.configFiles.length" class="text-xs text-muted font-mono mb-2 break-all">
        {{ s.configFiles.join(', ') }}
      </p>

      <div class="divide-y divide-default border border-default rounded-md">
        <div v-for="sv in s.services" :key="sv.id" class="flex items-center gap-2 px-2 py-1.5 text-sm">
          <UBadge :color="stateColor(sv.state)" variant="subtle" class="shrink-0">{{ sv.state }}</UBadge>
          <span class="font-medium">{{ sv.service }}</span>
          <span class="text-xs text-muted font-mono truncate">{{ sv.image }}</span>
          <span class="text-xs text-muted ml-auto truncate">{{ sv.status }}</span>
        </div>
      </div>
    </UCard>

    <UCard v-if="!loading && !stacks.length">
      <p class="text-muted text-sm text-center">
        Nenhuma stack Compose encontrada. Stacks são detectadas por containers com a
        label <code>com.docker.compose.project</code>.
      </p>
    </UCard>

    <UModal v-model:open="downOpen" title="Compose down">
      <template #body>
        <p class="text-sm text-muted">
          Executar <code>docker compose down</code> em
          <strong class="text-highlighted">{{ downTarget?.project }}</strong>?
          Os containers e networks da stack serão removidos.
        </p>
      </template>
      <template #footer>
        <div class="flex justify-end gap-2 w-full">
          <UButton color="neutral" variant="subtle" @click="downOpen = false">Cancelar</UButton>
          <UButton color="error" @click="onConfirmDown">Down</UButton>
        </div>
      </template>
    </UModal>

    <UModal v-model:open="groupCreateOpen" title="Novo grupo">
      <template #body>
        <UFormField label="Nome do grupo">
          <UInput v-model="groupName" placeholder="ex.: nitronews" class="w-full" @keydown.enter="createGroup" />
        </UFormField>
      </template>
      <template #footer>
        <div class="flex justify-end gap-2 w-full">
          <UButton color="neutral" variant="subtle" @click="groupCreateOpen = false">Cancelar</UButton>
          <UButton :disabled="!groupName.trim()" @click="createGroup">Criar</UButton>
        </div>
      </template>
    </UModal>

    <UModal v-model:open="memberOpen" title="Adicionar projeto ao grupo">
      <template #body>
        <div class="space-y-3">
          <UFormField label="De uma stack detectada" hint="projetos com containers já criados">
            <div class="flex gap-2">
              <USelect
                v-model="memberStack"
                :items="availableStacks"
                placeholder="Selecionar projeto"
                class="flex-1"
              />
              <UButton :disabled="!memberStack" @click="addMemberFromStack">Adicionar</UButton>
            </div>
          </UFormField>
          <USeparator label="ou" />
          <UButton icon="i-lucide-folder-open" color="neutral" variant="subtle" block @click="addMemberFromFile">
            Escolher um docker-compose.yml…
          </UButton>
          <p class="text-xs text-muted">
            Escolher o arquivo permite incluir projetos que ainda não têm containers.
            Requer a CLI do Docker para resolver o nome do projeto.
          </p>
        </div>
      </template>
      <template #footer>
        <div class="flex justify-end w-full">
          <UButton color="neutral" variant="subtle" @click="memberOpen = false">Fechar</UButton>
        </div>
      </template>
    </UModal>

    <USlideover v-model:open="logsOpen" :title="`Logs — ${logsProject}`" :ui="{ content: 'max-w-3xl' }">
      <template #body>
        <div class="flex flex-col gap-3 h-full">
          <UInput v-model="logSearch" icon="i-lucide-search" placeholder="Filtrar" size="sm" />
          <div
            ref="logBox"
            class="flex-1 min-h-64 font-mono text-xs bg-elevated rounded-md p-2 overflow-auto whitespace-pre-wrap break-all"
          >
            <div
              v-for="(l, i) in filteredLogLines"
              :key="i"
              :class="l.stream === 'stderr' ? 'text-error' : ''"
            >{{ l.text }}</div>
            <div v-if="!filteredLogLines.length" class="text-muted">Sem logs.</div>
          </div>
        </div>
      </template>
    </USlideover>
  </div>
</template>
