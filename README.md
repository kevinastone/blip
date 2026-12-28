# blip

A declarative, single-binary Rust RSS/Atom media watchlist reader designed for Kubernetes homelabs.

Inspired by Miniflux's speed and minimal footprint, `blip` focuses on **media search watchlists** (Torznab, Newznab, Knaben, and standard RSS/Atom feeds), manual read/unread release triage, quick-copy download links (`magnet:`, `.nzb`, `.torrent`), and **100% declarative configuration**.

## Highlights

- **Declarative-First (No Hidden SQL Defaults)**: Zero policy defaults baked into SQL DDL. Watchlists without an explicit interval override dynamically inherit `polling.default_interval_secs` from your config file, and watchlists themselves can be declared in YAML/TOML (`merge` or pure GitOps `strict` reconciliation) with `${ENV_VAR}` secret expansion.
- **Unified Multi-Backend Storage**: Single Rust-defined migration (`sea-orm-migration`) and query layer supporting **CloudNativePG PostgreSQL** (`postgres://...`) and **SQLite** (`sqlite://...`) from the same binary.
- **Media-Aware RSS & Atom Parser**: Extracts `<enclosure>`, `<comments>`, and `<torznab:attr>` / `<newznab:attr>` attributes (`magneturl`, `infohash`, `size`, `seeders`, `peers`, `category`) while cleanly separating the release details web page from the download link.
- **Indexer-Friendly Poller**: Conditional `ETag` (`If-None-Match`) and `Last-Modified` (`If-Modified-Since`) requests, jittered intervals, `Retry-After` / exponential backoff, and `seen_guids` tombstones so pruned read items are never re-imported as unread.
- **API-First + Self-Contained SSR UI**: Exposes a clean `/api/v1/*` JSON REST API alongside an embedded dark-mode Askama web UI (zero external CDN assets, clipboard support over both HTTP and HTTPS, and `j`/`k`/`c`/`m`/`s`/`v` keyboard shortcuts).

## Quick Start

```bash
# Run locally with SQLite (auto-creates blip.db)
cargo run

# Or run with a declarative config file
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
   - Nested maps deep-merge, later scalar values override earlier ones, and **`watchlists` arrays concatenate across files** — so static settings can live in a `ConfigMap` (`10-settings.yaml`) while private feed URLs live in one or more Kubernetes `Secret`s (`20-watchlists.yaml`).
2. **Hierarchical Environment Variables (`BLIP__*`)**:
   - Every nested setting can be configured via `BLIP__<SECTION>__<KEY>` (for example, `BLIP__POLLING__DEFAULT_INTERVAL_SECS=900`, `BLIP__DATABASE__MAX_CONNECTIONS=20`, `BLIP__RECONCILE__MODE=strict`).
   - Top-level convenience aliases (`DATABASE_URL`, `BIND_ADDR`, `LOG_FORMAT`, `BLIP_WATCHLISTS`) are also supported.
3. **Placeholder Expansion**:
   - String values support `${VAR}` and `${VAR:-default}` interpolation.

See [`blip.example.yaml`](./blip.example.yaml) for all options.

### Reconcile Modes (`reconcile.mode`)

- `merge` *(default)*: Upserts watchlists declared in `blip.yaml` (marked with a `CONFIG` badge) while still allowing ad-hoc watchlists via the web UI or REST API.
- `strict`: Pure GitOps mode — the config file is the single source of truth. Watchlists removed from `blip.yaml` are pruned from the database on startup, and imperative watchlist mutations via UI/API are disabled.

## REST API (`/api/v1`)

| Endpoint | Description |
| :--- | :--- |
| `GET /healthz` / `GET /readyz` | Liveness and DB readiness probes |
| `GET /api/v1/status` | Runtime backend, reconcile mode, polling defaults, and entry counts |
| `GET /api/v1/watchlists` | List watchlists with unread/total counts and masked feed URLs |
| `POST /api/v1/watchlists` | Create a watchlist and queue immediate poll |
| `POST /api/v1/watchlists/preview` | Dry-run fetch & parse a feed URL (`{"feed_url": "..."}`) |
| `PATCH /api/v1/watchlists/{id}` | Update title, URL, tag, `poll_interval_secs`, or `enabled` |
| `DELETE /api/v1/watchlists/{id}` | Delete watchlist and cascade entries |
| `POST /api/v1/watchlists/{id}/refresh` | Queue immediate poll for a single watchlist |
| `POST /api/v1/watchlists/refresh` | Queue immediate poll for all enabled watchlists |
| `GET /api/v1/entries` | Filter entries (`status=unread\|read\|all`, `starred`, `watchlist_id`, `tag`, `q`, `limit`, `offset`) |
| `PATCH /api/v1/entries/{id}` | Update `is_read` / `is_starred` |
| `POST /api/v1/entries/mark-read` | Bulk mark read (`entry_ids`, `watchlist_id`, `tag`, `query`, `before_id`) |

## Kubernetes & CloudNativePG Deployment (Helm)

A full Helm chart lives in [`charts/blip/`](./charts/blip/) and is published to GHCR at `oci://ghcr.io/kevinastone/blip/charts/blip`:

```bash
# Install from GHCR pointing at an existing CloudNativePG `<cluster>-app` Secret and an external watchlists Secret
helm upgrade --install blip oci://ghcr.io/kevinastone/blip/charts/blip \
  --namespace media --create-namespace \
  --set database.existingSecret.name=blip-db-app \
  --set 'extraConfigSecrets[0].name=blip-watchlists'

# Or provision a dedicated CloudNativePG `Cluster` custom resource alongside blip
helm upgrade --install blip oci://ghcr.io/kevinastone/blip/charts/blip \
  --namespace media --create-namespace \
  --set cnpg.enabled=true
```

Key [`values.yaml`](./charts/blip/values.yaml) features:
- **Database modes**: Existing CNPG/Postgres Secret (`database.existingSecret`), chart-managed CloudNativePG `Cluster` (`cnpg.enabled: true`), or SQLite PVC (`sqlite.persistence.enabled: true`, auto-switching Deployment strategy to `Recreate`).
- **Declarative `conf.d` projection**: Projects [`configmap.yaml`](./charts/blip/templates/configmap.yaml) (`10-settings.yaml`), optional `secretWatchlists` (`20-watchlists.yaml`), and any `extraConfigSecrets` (ExternalSecrets / SOPS / SealedSecrets) into `/etc/blip/conf.d`.
- **Ingress & Gateway API**: Optional `ingress.enabled` and `httpRoute.enabled` (`gateway.networking.k8s.io/v1`).
