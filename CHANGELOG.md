# Changelog

## [0.3.2](https://github.com/kevinastone/blip/compare/v0.3.1...v0.3.2) (2026-12-31)


### Features

* **web:** live-update relative timestamps with visibility-aware reactive clock ([eafd37c](https://github.com/kevinastone/blip/commit/eafd37c97f90fd6b87e8d727209b94324c71b636))
* **web:** load entries and detail via SvelteKit +page.ts for hover preloading ([63da3b5](https://github.com/kevinastone/blip/commit/63da3b5406b7098cc2204b8d68fa9eeff8e502f7))
* **web:** preserve back navigation and add EntryDetailView shortcuts and error banner ([5e60ba2](https://github.com/kevinastone/blip/commit/5e60ba23bf81a9259d409f605af5a1e3c09f353a))


### Bug Fixes

* **storage:** escape LIKE wildcards in entry title search ([100a5ad](https://github.com/kevinastone/blip/commit/100a5ad1a42932cc85e1fa9c9cd846db1620abb7))
* **web:** surface shell startup errors with retry and show pagination item range ([703fca0](https://github.com/kevinastone/blip/commit/703fca0c8521dfc1968dc2350f6dc58469fe844e))

## [0.3.1](https://github.com/kevinastone/blip/compare/v0.3.0...v0.3.1) (2026-12-30)


### Bug Fixes

* **parser:** decode HTML5 entities in titles and descriptions ([c86b3b3](https://github.com/kevinastone/blip/commit/c86b3b3aa1614b95b2c807f85606830a26fff9b9))
* **storage:** refresh changed entry titles on repoll ([9c6c0a2](https://github.com/kevinastone/blip/commit/9c6c0a2d2011645c39f243c3a1b6743dbc5a76c2))

## [0.3.0](https://github.com/kevinastone/blip/compare/v0.2.2...v0.3.0) (2026-12-30)


### ⚠ BREAKING CHANGES

* **api:** use path-based entry endpoints for watchlists, tags, and views

### Features

* **api:** use path-based entry endpoints for watchlists, tags, and views ([449512d](https://github.com/kevinastone/blip/commit/449512deb2caa1d9a893d571d494dcaad2260c32))


### Bug Fixes

* **http:** prevent SSE /api/v1/events timeouts behind Envoy Gateway ([ff31358](https://github.com/kevinastone/blip/commit/ff31358231ec5c09d823712f45b0c2ff908af593))
* **web:** match select dropdown height to toolbar inputs and buttons ([359287d](https://github.com/kevinastone/blip/commit/359287d20af6394fa457e63c9c26fb2f0d622dad))
* **web:** use path-based routes for watchlists, tags, and entry views ([80d8d22](https://github.com/kevinastone/blip/commit/80d8d22ddab7cfaccc1e1601ed1956cc70eebf1e))

## [0.2.2](https://github.com/kevinastone/blip/compare/v0.2.1...v0.2.2) (2026-12-29)


### Bug Fixes

* **http:** allow inline style attributes in CSP for SvelteKit announcer ([dc93820](https://github.com/kevinastone/blip/commit/dc93820aed31d6af3d12e6581b778bb8d3347afc))

## [0.2.1](https://github.com/kevinastone/blip/compare/v0.2.0...v0.2.1) (2026-12-29)


### Features

* **api:** add SSE /api/v1/events poll notifications and live UI refresh ([5b1521c](https://github.com/kevinastone/blip/commit/5b1521ccd175519ed0ffa2adfc166049d670b6dc))
* **api:** add SSE /api/v1/events poll notifications and live UI refresh ([656c69a](https://github.com/kevinastone/blip/commit/656c69a3bfeeb4a983aede2b746eadb8ab049e36))

## [0.2.0](https://github.com/kevinastone/blip/compare/v0.1.5...v0.2.0) (2026-12-29)


### ⚠ BREAKING CHANGES

* drop unused watchlist site_url and standardize on url
* Target configs now nest driver settings under sabnzbd/qbittorrent/webhook sub-blocks (with qbittorrent.auth), unprefixed legacy env aliases are removed in favor of BLIP__* + DATABASE_URL, watchlists JSON responses expose masked feed_url with nested poll/counts objects, entries JSON responses nest watchlist metadata under watchlist and pagination under pagination, and /api/v1/status groups polling and retention status.
* **storage:** Replaces time-based retention (`retention.prune_read_after_days` / `RETENTION_DAYS`, Helm `config.retention.pruneReadAfterDays`, and `/api/v1/status` `retention_days`) with per-watchlist window retention (`retention.max_entries_per_watchlist` / `RETENTION_MAX_ENTRIES`, Helm `config.retention.maxEntriesPerWatchlist`, and `/api/v1/status` `retention_max_entries_per_watchlist`).

### Features

* **storage:** batched poll upserts, sort_at indexes, and per-watchlist window retention ([17f368f](https://github.com/kevinastone/blip/commit/17f368f9abc4b825713764fdc83906745e91cf1a))
* **ui:** migrate from Askama/htmx SSR to embedded Svelte + Vite + Tailwind CSS v4 SPA ([adaeccd](https://github.com/kevinastone/blip/commit/adaeccd30bb2bc59735c2f1648ba6b069b923720))
* **ui:** migrate from Askama/htmx SSR to embedded Svelte + Vite + Tailwind CSS v4 SPA ([81fcbe0](https://github.com/kevinastone/blip/commit/81fcbe01729396e4e7065333bdab8f439b3a381c))


### Bug Fixes

* **ci:** prevent push runs on main from evicting pending workflow runs ([cb36aa0](https://github.com/kevinastone/blip/commit/cb36aa012db9966e87cb3334de9463e6dc0a7d2f))
* **ui:** add dark color-scheme meta tag to app.html ([f7237b7](https://github.com/kevinastone/blip/commit/f7237b731d29497303bf4eae363ee16bdf079a34))
* **ui:** handle numeric input bindings for poll interval overrides ([517e004](https://github.com/kevinastone/blip/commit/517e0044c86e5c5e70c9a4b8cc0beb60a77287db))


### Code Refactoring

* drop unused watchlist site_url and standardize on url ([2ed78a7](https://github.com/kevinastone/blip/commit/2ed78a7ab06a57b9ac8ba89deb8c6ea635a793c0))
* normalize domain models, target drivers, and API/config schemas ([734778b](https://github.com/kevinastone/blip/commit/734778b393ad51f93ce895e14716f93c8f1d1a89))

## [0.1.5](https://github.com/kevinastone/blip/compare/v0.1.4...v0.1.5) (2026-12-28)


### Features

* **feeds:** sanitize and render feed description HTML with ammonia ([14bd334](https://github.com/kevinastone/blip/commit/14bd334b3b86d585f2291ccde8b137da1f62118e))
* **ui:** add Unread/All status toggle preserving active filters ([8c6b23a](https://github.com/kevinastone/blip/commit/8c6b23a1018daeaa8aaf086dcf2e066517c60398))


### Bug Fixes

* **poller:** backfill missing entry_url and summary on re-poll ([252df14](https://github.com/kevinastone/blip/commit/252df14608a2c77f48f8bfce1e2c59ed1daada1a))

## [0.1.4](https://github.com/kevinastone/blip/compare/v0.1.3...v0.1.4) (2026-12-28)


### Bug Fixes

* **ci:** run publish-chart when invoked via release-please workflow_call ([18056ce](https://github.com/kevinastone/blip/commit/18056ce3546806827ee6c56e8efc04e8138fb22e))

## [0.1.3](https://github.com/kevinastone/blip/compare/v0.1.2...v0.1.3) (2026-12-28)


### Features

* **ui:** add inline watchlist editing and support clearing optional fields ([48930fb](https://github.com/kevinastone/blip/commit/48930fb4ec70a1ab5c99be1b52d0d37872fdbe87))
