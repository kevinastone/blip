# AGENTS.md

Guidance for AI coding agents working in `blip`.

## Project Overview

`blip` is a declarative, single-binary Rust RSS/Atom/Torznab/Newznab media watchlist reader with an embedded Svelte 5 SPA and a Kubernetes Helm chart.

### Repository Layout

```text
blip/
├── crates/blip-parser/ # Standalone RSS/Atom/RDF/Torznab/Newznab XML feed parser crate
├── src/                # Rust backend (domain, config, storage, ingest, dispatch, http, service, metrics)
├── tests/integration/  # Rust integration tests (SQLite + PostgreSQL)
├── web/                # SvelteKit static SPA (Svelte 5 + TS + Tailwind v4 under web/routes/)
├── dist/               # Vite build output (gitignored, embedded via rust-embed in src/http/assets.rs)
├── charts/blip/        # Helm chart
├── mise.toml           # Dev toolchain config (reads rust-toolchain.toml + package.json devEngines)
├── rust-toolchain.toml # Rust toolchain (stable + rustfmt, clippy)
└── package.json        # Frontend dependencies, scripts, and devEngines (Node + pnpm)
```

## Toolchain & Setup

- Tools (`rust`, `node`, `pnpm`, `helm`) are managed by **`mise`** via `mise.toml`, `rust-toolchain.toml`, and `package.json` (`devEngines`). Keep version pins in their idiomatic files rather than duplicating them.
- Release builds embed `dist/` via `rust-embed` (`#[folder = "dist/"]` in `src/http/assets.rs`) and require `pnpm run build` first. Debug builds (`cargo run`, `cargo test`) serve `dist/` transparently from disk when present and do not require building the frontend.

## Validation Commands

Run the relevant checks before committing:

- **Frontend (`web/`):**
  ```bash
  pnpm run format   # biome check --write .
  pnpm run lint     # biome check .
  pnpm run check    # svelte-check --tsconfig ./tsconfig.json
  pnpm run test     # vitest run
  pnpm run build    # vite build -> dist/
  ```
- **Rust (`src/`, `tests/`):**
  ```bash
  cargo fmt --all
  cargo clippy --all-targets -- -D warnings
  cargo test
  ```
- **Helm (`charts/blip/`):**
  ```bash
  helm lint charts/blip --strict
  helm template blip charts/blip > /dev/null
  ```

## Architecture & Conventions

- **Domain purity:** Keep `src/domain/` free of UI, CSS, HTTP, or presentation formatting concerns.
- **Declarative-first:** Do not hardcode policy defaults in SQL migrations. Config-managed watchlists (`managed_by_config`) must reject declarative-field `PATCH` mutations with `409 Conflict`.
- **Security & CSP:** Maintain strict CSP (`script-src 'self'`, `style-src 'self'`, no `'unsafe-inline'`). Never log or return raw secret feed URLs or API keys — always go through `SecretFeedUrl` / masked URLs.
- **Conventional Commits:** This repo uses `release-please`. Use `feat:` / `fix:` only for user-facing or chart changes that should cut a release (`feat!:` for breaking changes), and `refactor:` / `chore:` / `ci:` / `test:` / `docs:` for internal changes.

## Version Control Rules

- **Version Control (`jj`):** Prefer Jujutsu (`jj`) over `git` for all version control operations (checking status/history, creating/describing commits, etc.). Fall back to `git` only if `jj` is not installed in the current environment.
- **Commit Rule:** AI agents must always commit their changes locally using `jj` once a task is finished (after formatting with `cargo fmt` / `pnpm run format` and running all relevant validation).
- **Push Rule:** AI agents must **never** run `jj git push` (or `git push`) without explicit user consent. Always verify and ask the user before pushing changes to remote.
- **Pull Requests:** Submit changes via pull requests unless the user explicitly asks to push directly to `main`.
