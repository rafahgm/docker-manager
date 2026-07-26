# CLAUDE.md

Orientações para o Claude Code trabalhar neste repositório.

## Visão geral

**Docker Manager** — app GUI desktop para gerenciar Docker / Docker Compose, com o
objetivo de paridade de funcionalidades com o Docker Desktop. Multiplataforma:
**Linux** (nativo e rootless) e **Windows** (conectando ao Docker no WSL via TCP).

O planejamento completo em fases está em [ROADMAP.md](ROADMAP.md). **Leia o ROADMAP
antes de implementar features** — o foco atual é o gerenciamento de containers.

## Stack

- **Frontend:** Nuxt 4 (Vue 3) rodando como SPA (`ssr: false`), servido pelo Tauri.
  UI com **@nuxt/ui v4** (Tailwind v4); ícones **lucide** via `@iconify-json/lucide`
  (bundle local, sem rede — importante no app desktop).
- **Backend/desktop:** Tauri 2 (Rust). Comunicação com o Docker via crate `bollard`
  (Docker Engine API). *Ainda não inicializado — ver "Status atual".*
- **Gerenciador de pacotes:** **pnpm** (há `pnpm-lock.yaml` e `pnpm-workspace.yaml`).
  Use `pnpm`, não `npm`.

## Comandos

```bash
pnpm install        # instalar dependências
pnpm dev            # dev server do Nuxt (localhost:3000)
pnpm generate       # gerar SPA estática em .output/public (usada pelo Tauri build)
pnpm build          # build Nuxt (SSR — não usado pelo empacotamento Tauri)

# Quando o Tauri estiver configurado (Fase 0):
pnpm tauri dev      # roda o app desktop em modo dev
pnpm tauri build    # empacota o app desktop
```

Rust/Cargo (necessário para o Tauri) está instalado nesta máquina.

## Estrutura

```
app/            # código-fonte do Nuxt (app.vue, futuramente pages/, components/, composables/)
public/         # assets estáticos
nuxt.config.ts  # config do Nuxt
src-tauri/      # (a criar) crate Rust do Tauri: comandos, conexão Docker, tauri.conf.json
ROADMAP.md      # plano de fases do projeto
```

## Arquitetura (decisões que guiam a implementação)

- **Camada de conexão abstrata (Rust):** resolve o endpoint do Docker conforme o
  ambiente e o resto do app não precisa saber onde o daemon está:
  - Linux nativo: unix socket `/var/run/docker.sock`
  - Linux rootless: `$XDG_RUNTIME_DIR/docker.sock` (ex.: `/run/user/1000/docker.sock`)
  - Windows → WSL: TCP `tcp://localhost:2375` (sem TLS no MVP — ver riscos no ROADMAP).
    A exposição TCP é **configurada pelo próprio usuário** (Docker Desktop ou
    `dockerd -H`); o app apenas conecta e instrui como habilitar.
- **Fronteira Rust↔Nuxt:** Tauri commands (`invoke`) para RPC; operações de longa
  duração (logs, stats, events, exec) via streaming (`tauri::ipc::Channel` / eventos),
  não polling.
- **Estado reativo:** preferir o stream de Docker events (`/events`) a polling para
  manter a UI de containers atualizada.
- **Frontend:** Nuxt em SPA; Pinia para estado; composable `useDocker` encapsulando
  os `invoke()`.

## Status atual

### Fase 0 — fundação (concluída, exceto validação visual + CI)
- [x] Scaffold Nuxt 4 (minimal) com pnpm; pacote `docker-manager`
- [x] Tauri 2 (`src-tauri/`): `beforeDevCommand: pnpm dev`, `devUrl: http://localhost:3000`,
      `frontendDist: ../.output/public`, identifier `com.dockermanager.app`
- [x] `nuxt.config.ts` ajustado para Tauri (`ssr: false`, `devServer.host`, envPrefix)
- [x] Comando `ping` Rust↔frontend; `cargo check` passando
- [ ] Validar `pnpm tauri dev` abrindo a janela (requer ambiente gráfico)
- [ ] CI de build (Windows + Linux)

### Fase 1 — conexão + listagem de containers (concluída)
- [x] Módulo `src-tauri/src/docker.rs`: resolução de endpoint (nativo/rootless/WSL-TCP)
      via `bollard`, `AppState` com o endpoint atual
- [x] Comandos: `get_endpoint`, `set_endpoint`, `test_connection` (versão do engine),
      `list_containers`
- [x] Composable `app/composables/useDocker.ts` + UI de conexão e tabela de containers
      em `app/app.vue`; `cargo check` passando (bollard 0.18)
- [x] UI migrada para **@nuxt/ui v4** (`UApp`, `UCard`, `UButton`, `UInput`, `UTable`,
      `UBadge`, `UAlert`, `UCollapsible`). CSS em `app/assets/css/main.css`
      (`@import "tailwindcss"; @import "@nuxt/ui";`); módulo em `nuxt.config.ts`.
      `pnpm generate` passando.
- [x] Conexão Windows→WSL via TCP configurada pelo usuário. A UI traz instruções
      (Docker Desktop / `dockerd -H`); o app não altera mais o WSL. Ver "Conexão
      Windows→WSL" abaixo.
- [x] Validado contra um daemon Docker real

### Fase 2 — ações de ciclo de vida do container (concluída)
- [x] Comandos Rust: `container_action` (start/stop/restart/pause/unpause/kill) e
      `remove_container(force)` em `src-tauri/src/docker.rs`
- [x] UI: menu de ações por linha (`UDropdownMenu`, contextual ao estado), toasts de
      resultado (`useToast`) e modal de confirmação (`UModal`) para kill/remove
- [x] Atualização reativa via Docker events: `watch_events` faz stream de `/events`
      (filtro `type=container`) e emite `docker-event`; o frontend escuta via
      `@tauri-apps/api/event` e faz refresh com debounce. Watchers antigos são
      superados por um contador de geração (`AppState.generation`)
- [x] Busca (nome/imagem), filtro por estado e ordenação por coluna na tabela
- [x] Validado contra um daemon Docker real

### Fase 3 — detalhes, logs e terminal (concluída)
- [x] `inspect_container`: inspect curado (imagem, comando, restart policy, portas,
      env, mounts, networks, labels). UI em `USlideover` (item "Detalhes")
- [x] Logs em streaming via `tauri::ipc::Channel`: `stream_logs`/`stop_logs`
      (sessões canceláveis por id). UI com follow, timestamps, busca, limpar e
      download (diálogo nativo via `save_text_file`/`rfd`)
- [x] Terminal interativo (exec/TTY) com **xterm.js** (`app/components/AppTerminal.vue`):
      `start_terminal` (create_exec + start_exec, TTY), stdin via `terminal_write`
      (mpsc `tokio` → writer task), stdout via Channel; `terminal_close` encerra a
      sessão. Só habilitado para containers `running`
- [x] Resize do PTY ligado: `resize_terminal` (via `resize_exec`) sincroniza o TTY
      com o `fit` do xterm (inicial + `ResizeObserver` com debounce). A sessão guarda
      o `exec_id` em `AppState.exec_sessions` para isso
- [x] Validado contra um daemon Docker real

### Fase 4 — métricas e monitoramento (em andamento)
- [x] `watch_stats(ids)`: um stream `docker.stats` por container (running), computa
      CPU% (deltas cpu/precpu), memória (usage − inactive_file / limit), totais de
      rede e block-IO, e emite `stats-event`. Supersede via `AppState.stats_gen`
- [x] Frontend: `onStat` mantém `stats` (último valor) + `statHistory` (série p/
      sparkline) + `statRates` (taxa/s de rede e disco). `syncStatsWatch` só reinicia
      quando o conjunto de containers running muda
- [x] Sparklines de CPU e memória na tabela (`app/components/Sparkline.vue`, SVG)
- [x] Cards de recursos no painel de detalhes (CPU, memória, rede/s, disco I/O/s)
- [x] Validado contra um daemon Docker real

### Fase 5 — imagens (concluída)
- [x] Comandos Rust: `list_images`, `remove_image(force)`, `prune_images(danglingOnly)`,
      `pull_image` (progresso via `Channel`), `search_images` (Docker Hub),
      `image_history`, `tag_image`, `run_container` (create + start)
- [x] Navegação por abas (`UTabs`) em `app.vue`: Containers / Imagens
- [x] `app/components/AppImages.vue`: tabela de imagens, remover (com force) e prune;
      pull com busca no Hub e progresso; histórico de camadas (`USlideover`); tag
- [x] Run container a partir de imagem (`USlideover` com portas/volumes/env/network/
      restart); emite `ran` → `app.vue` troca pra aba Containers e faz refresh
- [x] Util compartilhado `app/utils/format.ts` (`formatBytes`, `shortId`)
- [x] Validado contra um daemon Docker real

### Fase 6 — volumes e networks (concluída)
- [x] Volumes (Rust): `list_volumes`, `create_volume`, `remove_volume(force)`,
      `prune_volumes`, `volume_containers` (containers usando). UI em
      `app/components/AppVolumes.vue` (tabela, criar, remover, prune, detalhes)
- [x] Networks (Rust): `list_networks`, `inspect_network` (subnet/gateway/membros),
      `create_network`, `remove_network`, `connect_network`, `disconnect_network`,
      `prune_networks`. UI em `app/components/AppNetworks.vue` (tabela, criar, remover,
      prune, detalhes com conectar/desconectar; networks built-in não removíveis)
- [x] Abas Volumes e Networks adicionadas ao `UTabs` em `app.vue`
- [x] Validado contra um daemon Docker real

### Fase 7 — Docker Compose (concluída)
- [x] `list_stacks`: agrupa containers pela label `com.docker.compose.project`
      (working_dir/config_files/service via labels); status por serviço
- [x] `stack_lifecycle(project, action)`: start/stop/restart em todos os containers
      da stack via bollard (sem CLI)
- [x] `compose_up`/`compose_down`: shell para `docker compose` (cwd = working_dir,
      `-f` por config file, `DOCKER_HOST` = endpoint atual). **Requer a CLI do Docker
      com o plugin compose no PATH.**
- [x] `stream_stack_logs`/`stop_stack_logs`: logs agregados por stack (um stream por
      container, prefixados com o serviço), superados por `stack_log_gen`
- [x] UI `app/components/AppStacks.vue` + aba Compose; viewer de logs agregados
- [x] Validado contra um daemon Docker real

### Grupos de projetos Compose (extra, pós-Fase 7)
Orquestra vários projetos docker-compose como um só (ex.: um produto + seus
serviços dependentes), respeitando ordem de dependência.
- [x] `stream_stack_logs(projects: Vec<String>)`: logs agregados de **N** projetos
      (prefixo `projeto/serviço` quando há mais de um)
- [x] `pick_compose_file`: diálogo nativo (`rfd`) para um `docker-compose.yml`,
      permitindo incluir projetos ainda sem containers
- [x] `compose_project_name`: resolve o nome via `docker compose config --format json`
- [x] UI: grupos persistidos em `localStorage` (`dm.composeGroups`) no `AppStacks.vue`.
      Card por grupo com status agregado e Up/Down/Start/Stop/Restart/Logs percorrendo
      os membros; **ordem importa** (up/start na ordem, down/stop reverso), membros
      reordenáveis (↑↓). Adicionar membro de stack detectada ou via arquivo
- [x] Validado contra um daemon Docker real

### Fase 8 — polimento e paridade final (em andamento)
- [x] Tema claro/escuro (`useColorMode`) com botão no cabeçalho
- [x] Multi-contexto: conexões salvas (nome + endpoint) em `localStorage`
      (`dm.connections`/`dm.endpoint`), seletor + salvar/remover no `app.vue`
- [x] Prune global / limpeza de disco: `system_df` (uso por tipo) e `prune_system`
      (containers/imagens/networks + volumes opcional); modal no cabeçalho
- [x] Reconexão automática: health check a cada 5s (`checkHealth`), estado
      `connected|reconnecting|disconnected` com alerta; ao recuperar, refaz refresh +
      watchers
- [x] Tray icon (feature `tray-icon`): menu Mostrar/Sair + clique esquerdo mostra a
      janela (`src-tauri/src/lib.rs`)
- [x] Notificações desktop (`tauri-plugin-notification` + `notification:default`):
      conexão perdida/reconectada e container `die`
- [x] Atalhos de teclado (`r` atualizar, `1-5` trocar de aba, `t` tema)
- [ ] Auto-update (fora do escopo por ora — depende de servidor de release + assinatura)
- [ ] Validar contra um daemon Docker real

## Conexão Windows→WSL (TCP)

No Windows o app conecta ao Docker do WSL por TCP em `tcp://localhost:2375`. A
exposição TCP é **responsabilidade do usuário** — o app apenas conecta e mostra
como habilitar (painel de instruções em `app/app.vue`):

- **Docker Desktop:** Settings → General → "Expose daemon on tcp://localhost:2375
  without TLS" → Apply & Restart.
- **Docker Engine no WSL (sem Desktop):** drop-in systemd em
  `/etc/systemd/system/docker.service.d/override.conf` adicionando
  `-H tcp://127.0.0.1:2375` ao `ExecStart`, seguido de `daemon-reload` + restart.

> Histórico: uma versão anterior automatizava isso com um relay `socat`
> (`src-tauri/src/wsl.rs`, comandos `wsl_*`, dependência `base64`). Foi **removida**
> por ser frágil e por rodar comandos privilegiados no WSL; a abordagem atual só
> instrui o usuário.

**Trade-off:** TCP sem TLS não tem autenticação — qualquer processo local alcança o
Docker. A UI avisa e recomenda `127.0.0.1` em vez de `0.0.0.0`.

## Convenções

- Escreva código que combine com o estilo já presente no arquivo.
- Comente com parcimônia; nomes descritivos.
