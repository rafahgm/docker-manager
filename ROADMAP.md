# Docker Manager — Roadmap (app nativo Windows)

App para gerenciar Docker / Docker Compose com paridade de funcionalidades com o
Docker Desktop, **nativo do Windows**: WinUI 3 dirigido por Rust, sem WebView e
sem runtime JavaScript.

Stack: **Rust + [`windows-reactor`](https://github.com/microsoft/windows-rs/blob/master/docs/crates/windows-reactor.md)**
(UI declarativa sobre WinUI 3) + **`windows-canvas`** (2D sobre Direct2D /
DirectWrite / D3D11) + **`bollard`** (Docker Engine API).

## Por que migrar (e o que se perde)

A versão anterior era **Tauri 2 + Nuxt 4**, com as Fases 0–8 implementadas e
validadas contra um daemon real. Ela está preservada em [`legacy/`](legacy/) e no
histórico da branch `main`.

- **Ganha:** UI nativa (controles, Mica, tema e acessibilidade do sistema), sem
  WebView2 nem bundle JS; binário único; gráficos 2D em Direct2D em vez de SVG;
  uma linguagem só no projeto.
- **Perde:** **suporte a Linux**. `windows-reactor` é WinUI 3, logo Windows-only.
  A camada Docker (`bollard`) continua portável — quem quiser Linux usa a branch
  `main`.
- **Custo:** as funcionalidades das Fases 1–8 precisam ser reimplementadas na UI
  nativa. A lógica de Docker **não** — `reference/docker.rs` já é a camada da
  versão Tauri com as amarras de UI removidas (funções async puras, streaming por
  `tokio::sync::mpsc` em vez de `tauri::ipc::Channel`).

## Arquitetura de base

### UI (windows-reactor)
- Uma função `Fn(&mut RenderCx) -> Element` por tela; estado em hooks
  (`use_state`, `use_ref`, `use_memo`, `use_effect`, `use_resource`).
- ~60 controles WinUI disponíveis (`list_view`, `navigation_view`, `tab_view`,
  `content_dialog`, `info_bar`, `command_bar`, …).
- Uma janela primária (`App`) e janelas secundárias sob demanda (`ReactorWindow`),
  todas na mesma thread STA.

### Threading (o ponto crítico do port)
- WinUI é STA: **toda** a UI roda numa thread só.
- I/O do Docker roda num runtime tokio em thread separada.
- O retorno para a UI é `cx.use_async_state()` → `AsyncSetState::call()`, que
  marshala a escrita de estado + o rerender para a thread de UI. Para casos fora
  de um hook, `cx.use_ui_marshaller()`.
- Streaming (logs, stats, events, exec) = task tokio que empurra num `mpsc` e
  aplica no estado pelo marshaller — o equivalente ao `tauri::ipc::Channel` antigo.

### Gráficos (windows-canvas)
- `animated_canvas(draw)` para conteúdo que anima por frame (pulsos, indicadores).
- `CanvasSwapChain` para conteúdo que só muda quando o dado muda — é o alvo dos
  sparklines de CPU/memória (fica ocioso entre amostras).
- `CanvasImageSource` para conteúdo estático redesenhado sob demanda.

### Deploy
- **Self-contained** (`windows_reactor_setup::as_self_contained()` no `build.rs`):
  o runtime do Windows App SDK é baixado no build e distribuído junto do `.exe`.
  Não exige instalação na máquina do usuário e dispensa `bootstrap()`.

---

## Fases

### Fase 0 — Fundação do projeto nativo ✅
- [x] Branch `feat/native-winui`; stack Tauri + Nuxt movida para `legacy/`.
- [x] Crate `docker-manager` na raiz: `Cargo.toml` (deps git pinadas em `rev`,
      edition 2024), `build.rs` self-contained, `src/main.rs`, `src/ui.rs`.
- [x] Janela WinUI 3 abrindo com backdrop Mica e título.
- [x] Superfície `windows-canvas` animada dentro da árvore reactor (valida
      Direct2D + o harness `SwapChainPanel`).
- [x] Ponte thread de trabalho → UI validada com um probe TCP no endpoint
      (`use_async_state` + `std::thread`), sem bollard ainda.
- [x] `cargo run` sobe o processo com a janela "Docker Manager" e 28 DLLs do App
      SDK ao lado do `.exe`; conferido visualmente.
- [x] CI (GitHub Actions, `windows-latest`): `fmt --check`, `clippy -D warnings`,
      `build` e `test` a cada push/PR; job `package` (release + artefato zipado
      do pacote self-contained) em tag `v*` ou disparo manual.
- ✅ Entregável: `cargo run` abre a janela nativa e o botão "Testar conexão"
  responde a partir de outra thread.

### Fase 1 — Camada Docker + conexão + listagem
- Portar `reference/docker.rs` para `src/docker/` (bollard + runtime tokio próprio).
- Resolução de endpoint: TCP (`tcp://localhost:2375`, Docker no WSL) e npipe;
  o socket unix some junto com o alvo Linux.
- Tela de conexão: endpoint, teste, versão do engine, indicador de saúde.
- `list_containers` num `list_view`: nome, imagem, status, portas, uptime.
- ✅ Entregável: lista de containers de um daemon real na UI nativa.

### Fase 2 — Ciclo de vida do container
- Start / Stop / Restart / Pause / Unpause / Kill / Remove por linha
  (`command_bar` ou flyout de menu), com `content_dialog` nas destrutivas.
- Stream de `/events` alimentando o estado pelo marshaller (sem polling).
- Busca, filtro por estado e ordenação.
- ✅ Entregável: lista que se atualiza sozinha + ações completas.

### Fase 3 — Detalhes, logs e terminal
- Painel de detalhes (inspect curado: env, mounts, networks, portas, labels).
- Logs em streaming com follow, timestamps, busca, limpar e salvar em arquivo.
- **Terminal (exec):** o xterm.js não vem junto. Decidir na fase:
  (a) emulador próprio desenhado com `windows-canvas` (controle total, mais
  trabalho), ou (b) hospedar um `WebView2` só para o terminal via
  `windows-webview` (reaproveita xterm.js, mas reintroduz o WebView).
- ✅ Entregável: paridade de logs; terminal conforme a decisão acima.

### Fase 4 — Métricas e monitoramento
- `/stats` por container running: CPU %, memória, rede, block I/O.
- Sparklines em `CanvasSwapChain` na lista + cards de recursos no painel.
- ✅ Entregável: dashboard de recursos por container.

### Fase 5 — Imagens
- Listar, pesquisar no Hub, pull (com progresso), remover, prune, histórico, tag.
- Criar container a partir de imagem (portas, volumes, env, network, restart).

### Fase 6 — Volumes e Networks
- Volumes: listar, criar, inspecionar, remover, prune, containers em uso.
- Networks: listar, criar, inspecionar, conectar/desconectar, remover, prune.

### Fase 7 — Docker Compose
- Stacks pela label `com.docker.compose.project`; up/down via CLI `docker compose`,
  start/stop/restart via bollard; logs agregados; status por serviço.
- Grupos de projetos (orquestração multi-projeto com ordem de dependência), hoje
  persistidos em `localStorage` — passam a arquivo de configuração local.

### Fase 8 — Polimento e paridade final
- Multi-contexto (conexões salvas) e persistência de config em disco.
- Tema claro/escuro seguindo o sistema (`use_color_scheme`), atalhos de teclado.
- Prune global / limpeza de disco.
- Tray icon e notificações (via `windows-rs` direto: `Shell_NotifyIcon` /
  `ToastNotification`).
- Reconexão automática e tratamento robusto de erros.

---

## Riscos / atenção

1. **`windows-reactor` é experimental e não está no crates.io.** As deps são git
   pinadas num `rev`; a API pode mudar entre commits. Atualizar é uma ação
   deliberada (trocar o `rev`), nunca automática.
2. **Terminal interativo** é o maior buraco de paridade — é a única peça sem
   equivalente direto na stack nativa (ver Fase 3).
3. **Windows-only** por decisão de stack; Linux fica na branch `main`.
4. **TCP sem TLS** (`tcp://localhost:2375`) não tem autenticação — qualquer
   processo local alcança o daemon. Exposição é habilitada pelo usuário; a UI
   avisa e recomenda `127.0.0.1`.
5. **Primeiro build precisa de rede:** o `build.rs` baixa o runtime do Windows
   App SDK (nuget) e o git dep clona o `microsoft/windows-rs` inteiro.
6. **Panics não podem desenrolar** através dos frames C++ do WinUI. O reactor
   captura nas fronteiras que controla; o perfil release usa `panic = "abort"`.
