# blip

A declarative, single-binary Rust RSS/Atom media watchlist reader designed for Kubernetes homelabs.

Inspired by Miniflux's speed and minimal footprint, `blip` focuses on **media search watchlists** (Torznab, Newznab, Knaben, and standard RSS/Atom feeds), manual read/unread release triage, quick-copy download links (`magnet:`, `.nzb`, `.torrent`), contextual one-click dispatch to **SABnzbd**, **qBittorrent**, or **Webhooks**, and **100% declarative configuration**.

## Highlights

- **Declarative-First (No Hidden SQL Defaults)**: Zero policy defaults baked into SQL DDL. Watchlists without an explicit interval override dynamically inherit `polling.default_interval_secs` from your config, and watchlists + download targets can be declared in YAML/TOML (`merge` or pure GitOps `strict` reconciliation) with `${ENV_VAR}` secret expansion.
- **Unified Multi-Backend Storage**: Single Rust-defined migration (`sea-orm-migration`) and query layer supporting **CloudNativePG PostgreSQL** (`postgres://...`) and **SQLite** (`sqlite://...`) from the same binary.
- **Media-Aware RSS & Atom Parser**: Extracts `<enclosure>`, `<comments>`, and `<torznab:attr>` / `<newznab:attr>` attributes (`magneturl`, `infohash`, `size`, `seeders`, `peers`, `category`) while cleanly separating the original release page from the download link.
- **Contextual Downloader & Webhook Dispatch**: Configure `sabnzbd`, `qbittorrent` (v5.2+ Bearer `api_key` or legacy username/password), or generic `webhook` targets. Action buttons appear contextually based on each entry's `payload_kind` (and optional `watchlist_tags`), with optional `proxy_fetch` and `auto_mark_read`.
- **Indexer-Friendly Poller & Bounded Window Retention**: Conditional `ETag` (`If-None-Match`) and `Last-Modified` (`If-Modified-Since`) requests, jittered intervals, `Retry-After` / exponential backoff, batched poll upserts, and per-watchlist window retention (`retention.max_entries_per_watchlist`, default `1000`, preserving unread & starred entries and bounding `seen_guids` tombstones) so low-frequency feeds keep their history while high-volume feeds never grow unbounded.
- **API-First + Self-Contained Embedded SPA**: Exposes a clean `/api/v1/*` JSON REST API alongside a Svelte + TypeScript + Vite + Tailwind CSS v4 SPA embedded directly into the binary via `rust-embed` (zero external CDN assets, strict `style-src 'self'` CSP, local-timezone timestamps, configurable sort order defaulting to newest first, and `j`/`k`/`Enter`/`v`/`d`/`c`/`m`/`s` keyboard shortcuts).

## Quick Start

```bash
# Build the embedded frontend bundle once (or run `pnpm run dev` for HMR)
pnpm install --frozen-lockfile
pnpm run build

# Run locally with SQLite (auto-creates blip.db)
cargo run

# Or run with a declarative config file (or conf.d directory)
cp blip.example.yaml blip.yaml
cargo run -- --config blip.yaml
```

Open `http://localhost:8080`.

## Declarative Configuration

`blip` uses [`figment`](https://docs.rs/figment) (`admerge`) to assemble configuration across multiple layered sources in order:

1. **Multiple files & `conf.d` directories**:
   - Repeatable `--config` / `-c` flags: `blip -c /etc/blip/base.yaml -c /etc/blip/secrets/watchlists.yaml`
   - Colon-separated `BLIP_CONFIG=/etc/blip/base.yaml:/etc/blip/secrets/watchlists.yaml`
   - Directory scanning: `blip --config=/etc/blip/conf.d` loads all `*.yaml`, `*.yml`, `*.toml`, and `*.json` files in lexical filename order (following Kubernetes `ConfigMap`/`Secret` symlinks while ignoring hidden `..data` directories).
   - Nested maps deep-merge, later scalar values override earlier ones, and **`watchlists` and `targets` arrays concatenate across files** — so static settings can live in a `ConfigMap` (`10-settings.yaml`) while private feed URLs (`20-watchlists.yaml`) and downloader credentials (`30-targets.yaml`) live in Kubernetes `Secret`s.
2. **Hierarchical Environment Variables (`BLIP__*`)**:
   - Every nested setting can be configured via `BLIP__<SECTION>__<KEY>` (for example, `BLIP__POLLING__DEFAULT_INTERVAL_SECS=900`, `BLIP__DATABASE__MAX_CONNECTIONS=20`, `BLIP__UI__DEFAULT_SORT=newest`, `BLIP__RECONCILE__MODE=strict`).
   - `DATABASE_URL` (standard CloudNativePG / Kubernetes convention), `BLIP_WATCHLISTS`, and `BLIP_TARGETS` are also supported.
3. **Placeholder Expansion**:
   - String values anywhere in the config tree support `${VAR}` and `${VAR:-default}` interpolation.

See [`blip.example.yaml`](./blip.example.yaml) for all options.

### Reconcile Modes (`reconcile.mode`)

- `merge` *(default)*: Upserts watchlists declared in config (marked with a `CONFIG` badge) while still allowing ad-hoc watchlists via the web UI or REST API.
- `strict`: Pure GitOps mode — config files are the single source of truth. Watchlists removed from config are pruned from the database on startup, and imperative watchlist mutations via UI/API are disabled.

### Download Targets (`targets`)

Targets are declared in config (or `BLIP_TARGETS` / Helm `secretTargets`) with a shared routing envelope and a driver-specific sub-block (`sabnzbd`, `qbittorrent`, or `webhook`):

| Target driver | Default `payload_kinds` | Driver Options |
| :--- | :--- | :--- |
| `sabnzbd` | `["nzb"]` | `url`, `api_key` (required), optional `category`, `proxy_fetch` (uploads `.nzb` via `mode=addfile`) |
| `qbittorrent` | `["magnet", "torrent"]` | `url`, optional `auth` (`{ api_key }` for ≥ v5.2.0 Bearer auth or `{ username, password }` for cookie login), `category`, `tags`, `paused`, `proxy_fetch` |
| `webhook` | `["magnet", "nzb", "torrent", "link"]` | `url`, `POST` JSON payload with custom `headers` |

Any target can also set `auto_mark_read`, override `payload_kinds`, and optionally scope itself to specific `watchlist_tags` (e.g., routing `#tv` and `#movies` to different categories). Credentials are never exposed by `/api/v1/targets` or HTML templates.

```yaml
targets:
  - id: sabnzbd
    name: SABnzbd
    auto_mark_read: true
    sabnzbd:
      url: http://sabnzbd.media.svc:8080
      api_key: "${SABNZBD_API_KEY}"
      category: movies

  - id: qbittorrent
    name: qBittorrent
    auto_mark_read: true
    qbittorrent:
      url: http://qbittorrent.media.svc:8080
      auth:
        api_key: "${QBIT_API_KEY}" # qBittorrent >= v5.2.0 (or username/password)
      tags: ["blip"]
```

## REST API (`/api/v1`)

| Endpoint | Description |
| :--- | :--- |
| `GET /healthz` / `GET /readyz` | Liveness and DB readiness probes |
| `GET /api/v1/status` | Runtime backend, reconcile mode, default sort, `polling` & `retention` status, and entry counts |
| `GET /api/v1/targets` | List enabled dispatch targets (redacted; no secrets) |
| `GET /api/v1/watchlists` | List watchlists with masked `url`, `poll` state, and `counts` |
| `POST /api/v1/watchlists` | Create a watchlist and queue immediate poll |
| `POST /api/v1/watchlists/preview` | Dry-run fetch & parse a feed URL (`{"url": "..."}`) |
| `PATCH /api/v1/watchlists/{id}` | Update `title`, `url`, `tag`, `poll_interval_secs`, or `enabled` |
| `DELETE /api/v1/watchlists/{id}` | Delete watchlist and cascade entries |
| `POST /api/v1/watchlists/{id}/refresh` | Queue immediate poll for a single watchlist |
| `POST /api/v1/watchlists/refresh` | Queue immediate poll for all enabled watchlists |
| `GET /api/v1/entries` | Filter entries (`status=unread\|read\|all`, `starred`, `watchlist_id`, `tag`, `q`, `sort`, `limit`, `offset`) |
| `PATCH /api/v1/entries/{id}` | Update `is_read` / `is_starred` |
| `POST /api/v1/entries/{id}/dispatch` | Dispatch entry to a configured target (`{"target_id": "sabnzbd"}`) |
| `POST /api/v1/entries/mark-read` | Bulk mark read (`entry_ids`, `watchlist_id`, `tag`, `q`, `before_id`) |

## Kubernetes & CloudNativePG Deployment (Helm)

A full Helm chart lives in [`charts/blip/`](./charts/blip/) and is published on `v*` release tags to GHCR at `oci://ghcr.io/kevinastone/blip/charts/blip`:

```bash
# Install from GHCR pointing at an existing CloudNativePG `<cluster>-app` Secret and external Secrets
helm upgrade --install blip oci://ghcr.io/kevinastone/blip/charts/blip \
  --version 0.1.0 \
  --namespace media --create-namespace \
  --set database.existingSecret.name=blip-db-app \
  --set 'extraConfigSecrets[0].name=blip-watchlists' \
  --set 'extraConfigSecrets[1].name=blip-targets'

# Or provision a dedicated CloudNativePG `Cluster` custom resource alongside blip
helm upgrade --install blip oci://ghcr.io/kevinastone/blip/charts/blip \
  --version 0.1.0 \
  --namespace media --create-namespace \
  --set cnpg.enabled=true
```

Key [`values.yaml`](./charts/blip/values.yaml) features:
- **Database modes**: Existing CNPG/Postgres Secret (`database.existingSecret`), chart-managed CloudNativePG `Cluster` (`cnpg.enabled: true`), or SQLite PVC (`sqlite.persistence.enabled: true`, auto-switching Deployment strategy to `Recreate`).
- **Declarative `conf.d` projection**: Projects [`configmap.yaml`](./charts/blip/templates/configmap.yaml) (`10-settings.yaml`), optional `secretWatchlists` (`20-watchlists.yaml`), optional `secretTargets` (`30-targets.yaml`), and any `extraConfigSecrets` (ExternalSecrets / SOPS / SealedSecrets) into `/etc/blip/conf.d`.
- **Ingress & Gateway API**: Optional `ingress.enabled` and `httpRoute.enabled` (`gateway.networking.k8s.io/v1`).
