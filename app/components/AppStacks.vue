<script setup lang="ts">
import type { LogChunk, StackInfo } from '../composables/useDocker'

const docker = useDocker()
const toast = useToast()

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

onMounted(refresh)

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

async function openLogs(s: StackInfo) {
  logsProject.value = s.project
  logLines.value = []
  logsOpen.value = true
  await docker.streamStackLogs(s.project, appendChunk)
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
    </div>

    <UAlert
      v-if="error"
      color="error"
      variant="subtle"
      icon="i-lucide-triangle-alert"
      :description="error"
    />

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
            @click="openLogs(s)"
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
