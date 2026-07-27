// https://nuxt.com/docs/api/configuration/nuxt-config
export default defineNuxtConfig({
  compatibilityDate: '2025-07-15',
  devtools: { enabled: true },

  modules: ['@nuxt/ui'],
  css: ['~/assets/css/main.css', '@xterm/xterm/css/xterm.css'],

  // Tauri serves a static SPA — no SSR / Node runtime in the packaged app.
  ssr: false,

  devServer: {
    host: process.env.TAURI_DEV_HOST || 'localhost',
  },

  vite: {
    // Tauri drives the process; don't let Vite clear its logs.
    clearScreen: false,
    // Expose TAURI_* env vars to the client.
    envPrefix: ['VITE_', 'TAURI_'],
    server: {
      // Tauri expects a fixed port; fail instead of picking another.
      strictPort: true,
    },
  },
})
