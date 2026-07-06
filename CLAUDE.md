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
  - Windows → WSL: TCP `tcp://localhost:2375` (sem TLS no MVP — ver riscos no ROADMAP)
- **Fronteira Rust↔Nuxt:** Tauri commands (`invoke`) para RPC; operações de longa
  duração (logs, stats, events, exec) via streaming (`tauri::ipc::Channel` / eventos),
  não polling.
- **Estado reativo:** preferir o stream de Docker events (`/events`) a polling para
  manter a UI de containers atualizada.
- **Frontend:** Nuxt em SPA; Pinia para estado; composable `useDocker` encapsulando
  os `invoke()`.

## Status atual (Fase 0 — em andamento)

- [x] Scaffold Nuxt 4 (minimal) com pnpm
- [x] Renomear `package.json` para `docker-manager`
- [x] Inicializar Tauri 2 (`src-tauri/`) com `beforeDevCommand: pnpm dev`,
      `devUrl: http://localhost:3000`, `frontendDist: ../.output/public`,
      identifier `com.dockermanager.app`
- [x] Ajustar `nuxt.config.ts` para Tauri (`ssr: false`, `devServer.host`, envPrefix)
- [x] Comando de teste `ping` Rust↔frontend (`ping` em `src-tauri/src/lib.rs`,
      botão em `app/app.vue` via `invoke`)
- [x] `cargo check` da crate Rust passando (comando `ping` compila)
- [ ] Validar `pnpm tauri dev` abrindo a janela (requer ambiente gráfico)
- [ ] CI de build (Windows + Linux)

## Convenções

- Escreva código que combine com o estilo já presente no arquivo.
- Comente com parcimônia; nomes descritivos.
