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

`blip` loads `--config <path>` (or `BLIP_CONFIG`), supporting both **YAML** and **TOML** with `${VAR}` / `${VAR:-default}` interpolation and environment variable overrides (`DATABASE_URL`, `BIND_ADDR`, `LOG_FORMAT`, `DEFAULT_POLL_INTERVAL_SECS`, `RECONCILE_MODE`, `RETENTION_DAYS`).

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

## Kubernetes & CloudNativePG Deployment

Ready-to-use Kustomize manifests live in [`deploy/k8s/`](./deploy/k8s/):

- [`cnpg-cluster.example.yaml`](./deploy/k8s/cnpg-cluster.example.yaml): Example CloudNativePG `Cluster` (`blip-db`), which automatically provisions the `blip-db-app` Secret with a `uri` key.
- [`configmap.yaml`](./deploy/k8s/configmap.yaml): Declarative `/etc/blip/blip.yaml`.
- [`deployment.yaml`](./deploy/k8s/deployment.yaml): Non-root, read-only rootfs `Deployment` wiring `DATABASE_URL` from `blip-db-app`.
- [`service.yaml`](./deploy/k8s/service.yaml): ClusterIP service ready to expose behind your ingress auth gateway.
