import { invalidate } from '$app/navigation'
import { api } from './api'
import { ENTRIES_DEP, ENTRY_DEP } from './entries-load'
import type {
  EntryCounts,
  EntrySortOrder,
  StatusResponse,
  TargetSummary,
  Watchlist,
} from './types'

type InvalidateFn = (dep: string) => Promise<void>

async function defaultInvalidate(dep: string): Promise<void> {
  try {
    await invalidate(dep)
  } catch {
    // ignore if called before SvelteKit router initializes
  }
}

export class ShellState {
  status = $state<StatusResponse | null>(null)
  watchlists = $state<Watchlist[]>([])
  targets = $state<TargetSummary[]>([])
  counts = $state<EntryCounts>({ unread: 0, starred: 0, total: 0 })
  loading = $state(false)
  loadError = $state<string | null>(null)
  lastEntriesHref = $state<string | null>(null)
  private invalidateDep: InvalidateFn

  constructor(invalidateDep: InvalidateFn = defaultInvalidate) {
    this.invalidateDep = invalidateDep
  }

  defaultSort = $derived<EntrySortOrder>(this.status?.default_sort ?? 'newest')

  tags = $derived(
    Array.from(
      new Set(
        this.watchlists
          .map((w) => w.tag)
          .filter((t): t is string => Boolean(t?.trim())),
      ),
    ).sort((a, b) => a.localeCompare(b)),
  )

  watchlistById(id: number): Watchlist | null {
    return this.watchlists.find((w) => w.id === id) ?? null
  }

  async load(): Promise<void> {
    this.loading = true
    this.loadError = null
    try {
      const [st, wls, tgts] = await Promise.all([
        api.getStatus(),
        api.listWatchlists(),
        api.listTargets(),
      ])
      this.status = st
      this.counts = st.counts
      this.watchlists = wls
      this.targets = tgts
    } catch (err) {
      this.loadError =
        err instanceof Error ? err.message : 'Failed to load application state'
    } finally {
      this.loading = false
    }
  }

  recordEntriesHref(href: string): void {
    this.lastEntriesHref = href
  }

  async refreshWatchlists(): Promise<void> {
    try {
      this.watchlists = await api.listWatchlists()
    } catch {
      // ignore transient background count sync failures
    }
  }

  async reloadWatchlistsAndStatus(): Promise<void> {
    const [st, wls] = await Promise.all([api.getStatus(), api.listWatchlists()])
    this.status = st
    this.counts = st.counts
    this.watchlists = wls
    this.loadError = null
  }

  setCounts(next: EntryCounts): void {
    this.counts = next
  }

  async triggerRefresh(): Promise<void> {
    try {
      await Promise.all([
        this.invalidateDep(ENTRIES_DEP),
        this.invalidateDep(ENTRY_DEP),
        this.reloadWatchlistsAndStatus(),
      ])
    } catch {
      // ignore transient background refresh failures
    }
  }

  subscribeToEvents(): () => void {
    if (typeof EventSource === 'undefined') {
      return () => {}
    }

    let pendingRefresh = false
    const source = new EventSource('/api/v1/events')

    const onPolled = () => {
      if (document.visibilityState === 'hidden') {
        pendingRefresh = true
        return
      }
      void this.triggerRefresh()
    }

    const onVisibilityChange = () => {
      if (document.visibilityState === 'visible' && pendingRefresh) {
        pendingRefresh = false
        void this.triggerRefresh()
      }
    }

    source.addEventListener('polled', onPolled)
    document.addEventListener('visibilitychange', onVisibilityChange)

    return () => {
      source.removeEventListener('polled', onPolled)
      source.close()
      document.removeEventListener('visibilitychange', onVisibilityChange)
    }
  }
}

export const shell = new ShellState()
