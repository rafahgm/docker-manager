# Docker Manager — Roadmap

App GUI para gerenciar Docker / Docker Compose com paridade de funcionalidades
com o Docker Desktop. Multiplataforma: **Linux** (nativo e rootless) e **Windows**
(conectando ao Docker no WSL via TCP).

Stack: **Tauri 2 (Rust)** + **Nuxt 3 (Vue)**.

## Decisões iniciais
- **Scaffolding:** remover o projeto Flutter existente e recomeçar com Tauri + Nuxt.
- **Conexão Windows→WSL:** TCP simples (`tcp://localhost:2375`, sem TLS) no MVP,
  **habilitado pelo usuário** (Docker Desktop ou `dockerd -H`); o app instrui como
  fazer, sem alterar o WSL. Evoluir para socket relay (`npiperelay` + `socat`) numa
  fase posterior por segurança.
- **Foco inicial:** gerenciamento de containers.

## Arquitetura de base

### Backend (Rust / Tauri core)
- Docker Engine API via crate [`bollard`](https://crates.io/crates/bollard).
- Camada de **conexão abstrata** que resolve o endpoint conforme o ambiente:
  - Linux nativo: unix socket `/var/run/docker.sock`
  - Linux rootless: `$XDG_RUNTIME_DIR/docker.sock` (ex.: `/run/user/1000/docker.sock`)
  - Windows → WSL: TCP `tcp://localhost:2375`
- **Tauri commands** como fronteira RPC; operações de longa duração (logs, stats,
  events, exec) via streaming com `tauri::ipc::Channel` / eventos.

### Frontend (Nuxt 3)
- Modo SPA (`ssr: false`); assets servidos pelo Tauri (sem servidor Node em runtime).
- Pinia para estado; composable `useDocker` encapsulando os `invoke()`.
- UI: **@nuxt/ui v4** (Tailwind v4); ícones lucide com bundle local.

> Prioridade na Fase 1: abstração de conexão limpa — rootless e WSL-via-TCP só
> diferem no endpoint. O resto do app não deve saber onde o Docker está.

---

## Fases

### Fase 0 — Fundação do projeto
- **Pré-requisito: instalar Rust/Cargo** (não está instalado nesta máquina).
- Remover scaffolding Flutter; iniciar Tauri 2 + Nuxt 3.
- Nuxt como SPA, integrado a `tauri dev` / `tauri build`.
- CI básico (build Windows + Linux).
- ✅ Entregável: janela abre, frontend chama um comando Rust de teste (`ping`).

### Fase 1 — Conexão e listagem de containers (MVP)
- Módulo de conexão Rust com detecção/config de endpoint (socket nativo, rootless, TCP-WSL).
- Tela de configuração de conexão + teste + versão do engine (`/version`, `/info`).
- Listar containers (running + stopped): nome, imagem, status, portas, uptime.
- Indicador de saúde da conexão (conectado/desconectado/reconexão).
- ✅ Entregável: lista funcionando em Linux nativo, rootless e Windows→WSL.

### Fase 2 — Ações de ciclo de vida do container ✅ (validada em daemon real)
- [x] Start / Stop / Restart / Pause / Unpause / Kill / Remove.
- [x] Confirmações para ações destrutivas (kill/remove); erros claros via toasts.
- [x] Atualização reativa via Docker events (stream `/events`), não polling.
- [x] Busca/filtro (nome/imagem, estado) e ordenação por coluna.
- ✅ Entregável: gerenciamento completo de estado, lista atualiza sozinha.

### Fase 3 — Detalhes, logs e terminal (exec) ✅ (validada em daemon real)
- [x] Painel de detalhes: inspect (env, mounts, networks, portas, labels, restart policy).
- [x] Logs em streaming (follow, timestamps, busca, limpar, download).
- [x] Terminal interativo (exec) com xterm.js, com resize do PTY (`resize_exec`).
- ✅ Entregável: paridade com logs/terminal do Docker Desktop.

### Fase 4 — Métricas e monitoramento — implementada; falta validar em daemon real
- [x] Stats em tempo real (`/stats`): CPU %, memória, rede, disk I/O.
- [x] Sparklines na lista + cards de recursos no painel.
- ✅ Entregável: dashboard de recursos por container.

### Fase 5 — Imagens ✅ (validada em daemon real)
- [x] Listar, pesquisar (Docker Hub), pull, remover, prune, histórico/camadas, tags.
- [x] Run container a partir de imagem (portas, volumes, env, network, restart policy).
- ✅ Entregável: criar containers pela UI.

### Fase 6 — Volumes e Networks ✅ (validada em daemon real)
- [x] Volumes: listar, criar, inspecionar, remover, prune, ver containers usando.
- [x] Networks: listar, criar, inspecionar, conectar/desconectar, remover, prune.

### Fase 7 — Docker Compose ✅ (validada em daemon real)
- [x] Detectar stacks pela label `com.docker.compose.project`.
- [x] Up / down (CLI `docker compose`) e start / stop / restart por stack (bollard).
- [x] Logs agregados; status por serviço.
- ✅ Entregável: gerenciamento de stacks Compose.
  - Nota: up/down exigem a CLI do Docker (plugin compose) no PATH.

### Fase 8 — Polimento e paridade final (em andamento)
- [x] Multi-contexto / múltiplas conexões (trocar entre WSL, remoto, rootless).
- [x] Tema claro/escuro, persistência de config (conexões + endpoint em localStorage).
- [x] Atalhos de teclado.
- [x] Prune global / limpeza de disco.
- [x] Notificações, tray icon (auto-update fora do escopo por ora).
- [x] Reconexão automática e tratamento robusto de erros.

---

## Riscos / atenção
1. **WSL TCP sem TLS** expõe o daemon sem autenticação — o usuário habilita
   manualmente (a UI avisa); migrar para socket relay (`npiperelay` + `socat`) no
   futuro. A automação via `socat` no WSL foi tentada e removida por ser frágil.
2. **Rootless** tem limitações (rede/portas privilegiadas) — UI deve degradar bem.
3. **Streaming** (logs/stats/exec) é o ponto técnico mais delicado no bridge
   Rust↔Nuxt; prototipar com cuidado na Fase 3.
