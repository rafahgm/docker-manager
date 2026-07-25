<script setup lang="ts">
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'

const props = defineProps<{ containerId: string; name: string }>()

const docker = useDocker()
const el = ref<HTMLElement | null>(null)
const shellError = ref('')

let term: Terminal | null = null
let fit: FitAddon | null = null
let session: number | null = null
let resizeObserver: ResizeObserver | null = null
let resizeTimer: ReturnType<typeof setTimeout> | null = null

// Fit xterm to its container and push the new dimensions to the PTY, so
// full-screen apps (vim, htop) wrap correctly. Debounced against observer bursts.
function syncSize() {
  if (resizeTimer) clearTimeout(resizeTimer)
  resizeTimer = setTimeout(() => {
    fit?.fit()
    if (session != null && term) docker.resizeTerminal(session, term.rows, term.cols)
  }, 100)
}

onMounted(async () => {
  term = new Terminal({
    convertEol: true,
    fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace',
    fontSize: 13,
    cursorBlink: true,
    theme: { background: '#0a0a0a' },
  })
  fit = new FitAddon()
  term.loadAddon(fit)
  term.open(el.value!)
  fit.fit()

  term.onData((data) => {
    if (session != null) docker.terminalWrite(session, data)
  })

  try {
    // Prefer bash, fall back to sh — works across most images.
    session = await docker.startTerminal(
      props.containerId,
      ['/bin/sh', '-c', 'if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi'],
      (bytes) => term?.write(bytes),
    )
    // Sync the PTY to the current xterm size now that the session exists.
    if (term) docker.resizeTerminal(session, term.rows, term.cols)
  } catch (e) {
    shellError.value = String(e)
  }

  resizeObserver = new ResizeObserver(() => syncSize())
  resizeObserver.observe(el.value!)
  term.focus()
})

onBeforeUnmount(async () => {
  if (resizeTimer) clearTimeout(resizeTimer)
  resizeObserver?.disconnect()
  if (session != null) await docker.terminalClose(session)
  term?.dispose()
})
</script>

<template>
  <div class="h-full flex flex-col">
    <UAlert
      v-if="shellError"
      color="error"
      variant="subtle"
      icon="i-lucide-triangle-alert"
      :description="shellError"
      class="mb-2"
    />
    <div ref="el" class="flex-1 min-h-0 rounded-md overflow-hidden" style="background: #0a0a0a" />
  </div>
</template>
