<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'

const reply = ref('')
const error = ref('')

async function testPing() {
  error.value = ''
  try {
    reply.value = await invoke<string>('ping', { name: 'Docker Manager' })
  } catch (e) {
    error.value = String(e)
  }
}
</script>

<template>
  <div style="font-family: system-ui; padding: 2rem;">
    <NuxtRouteAnnouncer />
    <h1>Docker Manager</h1>
    <p>Fase 0 — teste de conexão Rust ↔ frontend</p>
    <button type="button" @click="testPing">Ping backend</button>
    <p v-if="reply" style="color: green;">{{ reply }}</p>
    <p v-if="error" style="color: red;">{{ error }}</p>
  </div>
</template>
