# Docker Manager

Gerenciador de Docker / Docker Compose **nativo do Windows** — WinUI 3 dirigido
por Rust, sem WebView e sem runtime JavaScript. Objetivo: paridade de
funcionalidades com o Docker Desktop.

- UI: [`windows-reactor`](https://github.com/microsoft/windows-rs/blob/master/docs/crates/windows-reactor.md) (declarativa, sobre WinUI 3)
- 2D: [`windows-canvas`](https://github.com/microsoft/windows-rs/blob/master/docs/crates/windows-canvas.md) (Direct2D / DirectWrite / D3D11)
- Docker: [`bollard`](https://crates.io/crates/bollard) (Docker Engine API)

O plano em fases está em [ROADMAP.md](ROADMAP.md).

> A versão anterior (Tauri 2 + Nuxt 4, multiplataforma) está preservada em
> [`legacy/`](legacy/) e na branch `main`.

## Requisitos

- Windows 10 1809+ / Windows 11
- Rust **1.95+** com o toolchain **MSVC** (`x86_64-pc-windows-msvc`)
- Rede na primeira compilação: o `build.rs` baixa o runtime do Windows App SDK e
  o Cargo clona o repositório `microsoft/windows-rs` (as deps ainda não estão no
  crates.io)

## Rodando

```bash
cargo run              # compila e abre a janela
cargo build --release  # binário otimizado em target/release
```

O deploy é **self-contained**: o runtime do Windows App SDK é copiado para junto
do `.exe`, então a máquina de destino não precisa instalar nada.

## Conectando ao Docker

No Windows o app fala com o daemon do WSL por TCP em `tcp://localhost:2375`. A
exposição TCP é **habilitada pelo usuário**:

- **Docker Desktop:** Settings → General → "Expose daemon on tcp://localhost:2375
  without TLS" → Apply & Restart.
- **Docker Engine no WSL (sem Desktop):** drop-in systemd em
  `/etc/systemd/system/docker.service.d/override.conf` adicionando
  `-H tcp://127.0.0.1:2375` ao `ExecStart`, seguido de `daemon-reload` + restart.

> TCP sem TLS não tem autenticação — qualquer processo local alcança o daemon.
> Prefira `127.0.0.1` a `0.0.0.0`.
