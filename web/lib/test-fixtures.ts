import type { Entry, StatusResponse, TargetSummary, Watchlist } from './types'

export function makeWatchlist(overrides: Partial<Watchlist> = {}): Watchlist {
  return {
    id: 1,
    title: 'Linux ISOs',
    url: 'https://feeds.example.com/linux.xml',
    tag: 'linux',
    poll_interval_secs: null,
    effective_poll_interval_secs: 1800,
    enabled: true,
    managed_by_config: false,
    created_at: '2026-12-01T00:00:00Z',
    poll: {
      last_polled_at: '2026-12-29T15:00:00Z',
      next_poll_at: '2026-12-29T15:30:00Z',
      last_error: null,
      consecutive_failures: 0,
    },
    counts: {
      unread: 3,
      total: 10,
    },
    ...overrides,
  }
}

export function makeEntry(overrides: Partial<Entry> = {}): Entry {
  return {
    id: 101,
    watchlist: { id: 1, title: 'Linux ISOs', tag: 'linux' },
    guid: 'guid-101',
    title: 'NixOS 26.11 Minimal ISO',
    entry_url: 'https://releases.example.com/nixos-26.11',
    download_url: 'magnet:?xt=urn:btih:abcdef1234567890',
    payload_kind: 'magnet',
    summary: { html: '<p>Official minimal ISO release.</p>' },
    published_at: '2026-12-29T14:00:00Z',
    discovered_at: '2026-12-29T14:05:00Z',
    is_read: false,
    is_starred: false,
    size_bytes: 1_073_741_824,
    seeders: 42,
    peers: 7,
    category: 'OS/Linux',
    infohash: 'abcdef1234567890',
    ...overrides,
  }
}

export function makeTarget(
  overrides: Partial<TargetSummary> = {},
): TargetSummary {
  return {
    id: 'qbit',
    name: 'qBittorrent',
    kind: 'qbittorrent',
    enabled: true,
    payload_kinds: ['magnet', 'torrent'],
    watchlist_tags: [],
    auto_mark_read: true,
    ...overrides,
  }
}

export function makeStatus(
  overrides: Partial<StatusResponse> = {},
): StatusResponse {
  return {
    version: '0.1.5',
    reconcile_mode: 'merge',
    default_sort: 'newest',
    database_backend: 'sqlite',
    watchlist_count: 2,
    counts: { unread: 3, starred: 1, total: 10 },
    polling: {
      enabled: true,
      default_interval_secs: 1800,
    },
    retention: {
      enabled: true,
      max_entries_per_watchlist: 1000,
    },
    ...overrides,
  }
}
