<script setup lang="ts">
import type { TableColumn } from '@nuxt/ui'
import type { ContainerInfo, EngineInfo } from './composables/useDocker'

const docker = useDocker()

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

function stateColor(state: string): 'success' | 'warning' | 'neutral' {
  if (state === 'running') return 'success'
  if (state === 'paused') return 'warning'
  return 'neutral'
}

const columns: TableColumn<ContainerInfo>[] = [
  { accessorKey: 'name', header: 'Nome' },
  { accessorKey: 'image', header: 'Imagem' },
  { accessorKey: 'state', header: 'Estado' },
  { accessorKey: 'status', header: 'Status' },
  { accessorKey: 'ports', header: 'Portas' },
]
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
        <UTable :data="containers" :columns="columns" :loading="loading">
          <template #state-cell="{ row }">
            <UBadge :color="stateColor(row.original.state)" variant="subtle">
              {{ row.original.state }}
            </UBadge>
          </template>
          <template #ports-cell="{ row }">
            <span class="font-mono text-xs">{{ row.original.ports.join(', ') }}</span>
          </template>
          <template #empty>
            <span class="text-muted">Nenhum container encontrado.</span>
          </template>
        </UTable>
      </UCard>
    </div>
  </UApp>
</template>
