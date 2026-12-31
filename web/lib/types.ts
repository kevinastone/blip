export type PayloadKind = 'magnet' | 'nzb' | 'torrent' | 'link'

export type EntryView = 'unread' | 'starred' | 'all'

export type EntryScope =
  | { kind: 'all' }
  | { kind: 'watchlist'; id: number }
  | { kind: 'tag'; tag: string }

export type EntrySortOrder =
  'newest' | 'oldest' | 'discovered_newest' | 'discovered_oldest'

export type ReconcileMode = 'merge' | 'strict'

export type TargetKind = 'sabnzbd' | 'qbittorrent' | 'webhook'

export interface EntryCounts {
  unread: number
  starred: number
  total: number
}

export interface StatusResponse {
  version: string
  database_backend: string
  reconcile_mode: ReconcileMode
  default_sort: EntrySortOrder
  polling: {
    enabled: boolean
    default_interval_secs: number
  }
  retention: {
    enabled: boolean
    max_entries_per_watchlist: number
  }
  watchlist_count: number
  counts: EntryCounts
}

export interface WatchlistPollState {
  last_polled_at: string | null
  next_poll_at: string
  last_error: string | null
  consecutive_failures: number
}

export interface WatchlistCounts {
  unread: number
  total: number
}

export interface Watchlist {
  id: number
  title: string
  url: string
  tag: string | null
  poll_interval_secs: number | null
  effective_poll_interval_secs: number
  enabled: boolean
  managed_by_config: boolean
  created_at: string
  poll: WatchlistPollState
  counts: WatchlistCounts
}

export interface WatchlistRef {
  id: number
  title: string
  tag: string | null
}

export type EntrySummary = { plaintext: string } | { html: string }

export interface EntryContent {
  guid: string
  title: string
  entry_url: string | null
  download_url: string | null
  payload_kind: PayloadKind
  size_bytes: number | null
  seeders: number | null
  peers: number | null
  category: string | null
  infohash: string | null
  summary: EntrySummary | null
  published_at: string | null
}

export interface Entry extends EntryContent {
  id: number
  watchlist: WatchlistRef
  discovered_at: string
  is_read: boolean
  is_starred: boolean
}

export interface EntryListPage {
  entries: Entry[]
  total_matching: number
  counts: EntryCounts
  limit: number
  offset: number
}

export interface ParsedFeed {
  title: string | null
  entries: EntryContent[]
}

export interface TargetSummary {
  id: string
  name: string
  kind: TargetKind
  payload_kinds: PayloadKind[]
  watchlist_tags: string[]
  auto_mark_read: boolean
  enabled: boolean
}

export interface DispatchReceipt {
  target_id: string
  target_name: string
  message: string
  auto_marked_read: boolean
}

export interface EntryMutationResponse {
  entry: Entry
  counts: EntryCounts
}

export interface DispatchMutationResponse {
  receipt: DispatchReceipt
  entry: Entry
  counts: EntryCounts
}

export interface MarkReadResponse {
  marked_read: number
  counts: EntryCounts
}

export interface EntriesQuery {
  scope: EntryScope
  view: EntryView
  q: string
  sort: EntrySortOrder | null
  limit: number
  offset: number
}
