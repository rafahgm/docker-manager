# CLAUDE.md

Orientações para o Claude Code trabalhar neste repositório.

## Visão geral

**Docker Manager** — app desktop para gerenciar Docker / Docker Compose, com o
objetivo de paridade de funcionalidades com o Docker Desktop. **Nativo do
Windows**: WinUI 3 dirigido por Rust, sem WebView e sem runtime JavaScript.

O planejamento em fases está em [ROADMAP.md](ROADMAP.md). **Leia o ROADMAP antes
de implementar features** — o foco atual é a Fase 1 (camada Docker + listagem).

> **Migração em andamento.** Até a Fase 8 este projeto era **Tauri 2 + Nuxt 4**
> (multiplataforma, tudo implementado e validado). Essa stack está preservada em
> `legacy/` e na branch `main`; a branch `feat/native-winui` recomeça o roadmap
> na UI nativa. A perda consciente é o **suporte a Linux** — WinUI 3 é Windows-only.

## Stack

- **UI:** [`windows-reactor`](https://github.com/microsoft/windows-rs/blob/master/docs/crates/windows-reactor.md)
  — UI declarativa estilo React (render fn + hooks) sobre **WinUI 3**.
- **2D:** [`windows-canvas`](https://github.com/microsoft/windows-rs/blob/master/docs/crates/windows-canvas.md)
  — Direct2D / DirectWrite / D3D11 com wrappers seguros.
- **Docker:** `bollard` (Docker Engine API) + runtime `tokio` próprio.
- **Toolchain:** Rust 1.95+, **edition 2024**, target `x86_64-pc-windows-msvc`.

> `windows-reactor`, `windows-canvas` e `windows-reactor-setup` **não estão
> publicados no crates.io** (os nomes de lá são placeholders `0.0.0`). As
> dependências vêm por **git**, pinadas num `rev` no `Cargo.toml`. Atualizar é uma
> ação deliberada: trocar os três `rev` juntos e rodar `cargo update`.

## Comandos

```bash
cargo run              # compila e abre a janela
cargo build            # build de debug
cargo build --release  # release (panic = "abort", lto, strip)
cargo check            # checagem rápida
cargo clippy           # lint
```

O primeiro build precisa de rede: o `build.rs` baixa o runtime do Windows App SDK
(nuget) e o Cargo clona o `microsoft/windows-rs`.

## Estrutura

```
Cargo.toml      # crate docker-manager (deps git pinadas), workspace exclui legacy/
build.rs        # windows_reactor_setup::as_self_contained()
src/main.rs     # App (janela, título, backdrop) → ui::home
src/ui.rs       # telas (render fns + hooks)
reference/      # docker.rs da versão Tauri, já desacoplado de UI — fonte do port
legacy/         # stack anterior (Tauri 2 + Nuxt 4) preservada para consulta
ROADMAP.md      # plano de fases
```

## Arquitetura (decisões que guiam a implementação)

- **Threading (o ponto crítico).** WinUI é STA: toda a UI numa thread só. I/O do
  Docker roda num runtime tokio em thread separada e o resultado volta para a UI
  por `cx.use_async_state()` → `AsyncSetState::call()` (marshala a escrita de
  estado + rerender para a thread de UI). Fora de um hook, `cx.use_ui_marshaller()`.
- **Streaming** (logs, stats, `/events`, exec): task tokio empurrando num
  `tokio::sync::mpsc`, aplicado no estado pelo marshaller. É o substituto do
  `tauri::ipc::Channel` da versão antiga.
- **Camada Docker desacoplada:** `reference/docker.rs` já expõe funções async
  puras sobre `bollard` (sem nada de UI) — portar para `src/docker/` mantendo essa
  fronteira; a UI nunca fala com o daemon direto.
- **Endpoint:** TCP (`tcp://localhost:2375`, Docker no WSL) e npipe. O unix socket
  saiu junto com o alvo Linux.
- **Gráficos:** `animated_canvas` para conteúdo que anima por frame;
  `CanvasSwapChain` para o que só muda quando o dado muda (sparklines de stats);
  `CanvasImageSource` para estático redesenhado sob demanda.
- **Panics não podem desenrolar** através dos frames C++ do WinUI (UB). O reactor
  captura nas fronteiras que controla (render, callbacks, `ErrorBoundary`); o
  perfil release usa `panic = "abort"`.

### Detalhes de API que já custaram tempo

- Os helpers de type ramp são **funções livres** (`title(..)`, `subtitle(..)`,
  `body(..)`, `caption(..)`), não métodos de `TextBlock`.
- `ElementExt` (`.margin`, `.grid_row`, `.width`, …) vale para `Element` e para os
  builders concretos — não para um `impl Into<Element>` opaco. Funções auxiliares
  de UI devem retornar `Element`.
- Handlers: passe o `SetState` direto (`.on_text_changed(set_text)`) em vez de
  embrulhar num closure — o setter é memoizado por slot e o reconciler consegue
  pular o controle inteiro.

## Status atual

### Fase 0 — fundação do projeto nativo (concluída)
- [x] Branch `feat/native-winui`; Tauri + Nuxt movidos para `legacy/`
- [x] Crate na raiz: `Cargo.toml`, `build.rs` (self-contained), `src/main.rs`, `src/ui.rs`
- [x] Janela WinUI 3 com backdrop Mica (`cargo run` sobe o processo com a janela)
- [x] Superfície `animated_canvas` dentro da árvore reactor (valida Direct2D)
- [x] Ponte thread de trabalho → UI: probe TCP do endpoint em `std::thread` com
      retorno por `use_async_state`
- [x] Conferência visual da janela pelo usuário
- [x] CI em `.github/workflows/ci.yml` (`windows-latest`): fmt, clippy `-D
      warnings`, build e test por push/PR; job `package` só em tag `v*` ou
      disparo manual. **CI verde é pré-requisito de commit:** rode
      `cargo fmt && cargo clippy --all-targets -- -D warnings` antes de fechar

### Próxima — Fase 1: camada Docker + conexão + listagem
Ver ROADMAP.md.

## Convenções

- Escreva código que combine com o estilo já presente no arquivo.
- Comente com parcimônia; nomes descritivos. Documentação e comentários em pt-BR.
- Não edite nada em `legacy/` — é referência congelada.
