# Contributing

**English** | [简体中文](CONTRIBUTING.md)

MINA is a **provider-backed desktop conversational agent**: inference comes from user-configured
model providers, while MINA owns provider connectivity, chat, identities, voices, generation tools
and local data. It is built with Tauri 2 and Rust. The key rule is to keep protocol differences
and credentials in the Rust core instead of bringing direct provider HTTP calls or local engine
management back into the product.

## Requirements

| Need | Version |
| --- | --- |
| macOS | 12.0+ |
| Xcode Command Line Tools | `swiftc` is needed when compiling the video muxer sidecar |
| Node.js | 24 (ships with `npm`) |
| Rust | stable via `rustup`; `cargo` must be on PATH |

After the first checkout:

```bash
npm install
```

## Local checks (all must pass before committing)

```bash
npm run build                                   # tsc --noEmit + vite build
cd src-tauri && cargo test                      # Rust unit tests
./scripts/check-version.sh                      # version manifests agree
make app                                        # release .app
```

`make test` runs the frontend build and Rust unit tests from the repository root. `make dev`
opens the Tauri window with frontend hot reload and incremental Rust builds.

## Architecture rules (review will send these back)

1. **The Rust core does not depend on the UI.** Provider protocols, the chat loop, identities,
   voices, media generation, workspaces and persistence must be testable under `cargo test` with
   no window. Window, menu and command registration stay in `lib.rs` / `commands.rs`.
2. **The frontend talks only through the Tauri bridge.** Pages use `invoke` and events from
   `src/lib/api.ts`; they never call external model APIs directly, read or store API keys, or
   mutate shared state behind the store.
3. **Provider differences stay in `providers.rs`.** Auth headers, URL construction, request
   bodies, streaming events, tool calls and error translation for OpenAI-compatible and Anthropic
   Messages protocols belong in Rust. UI consumes `ProviderView`, model capabilities and
   normalized errors; components must not duplicate protocol branches.
4. **Templates and presets stay declarative.** Local MIMI, OpenAI, Anthropic, DeepSeek,
   OpenRouter, Gemini, Ollama, LM Studio, SiliconFlow and Custom defaults belong to the provider
   layer. Do not scatter provider names into page-level `if` branches.
5. **Secrets stay out of UI snapshots, logs and errors.** The frontend receives only
   `hasApiKey` and a masked `apiKeyHint`; saving must never return the plaintext key. A blank
   edit draft keeps the old key; only an explicit clear removes it. Redact debug output and logs.
6. **Generation tools go through provider capabilities.** `generate_images`, `generate_speech`,
   video generation and portraits resolve through configured providers, model capabilities and
   global default roles. When no model matches, show a clear configuration prompt; never start a
   local engine or download weights.
7. **Local MIMI is an external HTTP provider.** MINA only calls the configured Base URL
   (default `http://127.0.0.1:9000/v1`). It never starts, stops or hosts mimi and never opens a
   local listening port.
8. **Keep the pure-agent boundary.** Do not reintroduce local engine start/stop, model
   downloads/management, overview, gallery, log pages, a local gateway/control API, or CLI/MCP.
   Legacy internal modules may still exist in the tree, but must not be registered as UI, Tauri
   commands or external contracts. Keep cleanup focused and covered by tests.
9. **Unknown capabilities degrade, never fail.** A provider returning an unknown capability or
   model field must still load; the UI disables only the matching entry point instead of crashing.
10. **There is one source for paths.** Support, media, provider, conversation and temporary paths
    come from `paths.rs` and their storage modules; never assemble them in components.
11. **Deletion requires confirmation.** Deleting providers, identities, voices, workspaces or
    conversations must explain the impact. Deleting a provider must state that its stored key is
    removed.

## Brand and default presets

- The product name is `MINA`; the official character is 「米娜娘」 with built-in id
  `mina-official`.
- The default accent is Royal Violet `#7c3aed`; official art lives in
  `docs/assets/mascot/mina-*.jpg`.
- Mina is the only built-in identity preset: do not bundle other example identities. She is
  also the initial and fallback default, built in and undeletable; the default voice follows
  the same rules. Editing, duplicating and resetting remain available. Update backend and
  frontend constants, default-value tests and [docs/mascot.md](docs/mascot.md) together.
- Do not reintroduce MIMI's warm-orange default, lightning-bolt hairpin or `mimi-official` as
  MINA defaults.
- Mina's system prompt should describe MINA as a conversational agent that connects to
  configured model providers — cloud services or an independently running local mimi — and does
  not manage local engines. Do not describe engine, gallery, overview or log pages as product
  features.

## Style

- **Rust**: `cargo fmt` and `cargo clippy --all-targets` must be clean. Return errors via
  `Result`; do not `unwrap()` runtime input on a request path. Redact before logging user-visible
  failures.
- **TypeScript / React**: strict `tsc`; components read the snapshot and subscribe only to the
  fields they need. All visual primitives come from `midou-ui` components and semantic tokens
  (`src/index.css` is only the Tailwind entry and token bridge); do not write private components
  or private styles, and do not introduce a second palette, radius scale or motion curve.
- **Comments: design notes are written in Chinese; interface docs for outside contributors are
  written in English.** Do not mix within a file. Comments explain "why", not "what".
- Add new settings under the existing seven sections; keep the page count minimal and focused on
  current agent capabilities.

## Tests

- Pure logic belongs in Rust with unit tests. If it can be asserted without a window, real network
  or an API key, it should not live only in a React component.
- Provider protocols (OpenAI-compatible and Anthropic), SSE parsing, tool calls, error
  normalization, secret redaction, default-role resolution, immutable built-in identity/voice and
  workspace/title behavior need direct tests.
- Tests touching paid or real provider APIs use a local mock server; never keep or send real keys
  in CI.
- At minimum keep `npm run build` green; walk through interaction changes in `make dev`.

## Commits and branches

Conventional Commits, with the module as scope:

```
feat(providers): support streaming Anthropic Messages
fix(chat): release the upstream request when generation stops
docs(mascot): update Mina's agent positioning
```

Types: `feat` / `fix` / `refactor` / `perf` / `test` / `docs` / `chore` / `build`.

One commit does one thing. Keep mechanical formatting or renames separate so
`git blame --ignore-rev` can skip them. Start every feature, fix or optimization from a fresh
branch off the latest `origin/main` (`feat/<slug>`, `fix/<slug>`, `chore/<slug>`,
`docs/<slug>`), push and open a PR. Never edit or push `main` directly.

## Version

`VERSION` is the only source of truth. `scripts/version.sh` reads it and
`scripts/check-version.sh` verifies `package.json`, `package-lock.json`,
`src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json` and any legacy manifests still referenced by
version scripts. It must also match the release tag. Synchronizing the legacy `cli/` manifest
does not make the CLI a supported product surface.

## License

By submitting, you agree to license your contribution under [MIT](LICENSE).
