import { api } from './api'
import type {
  EntryCounts,
  StatusResponse,
  TargetSummary,
  Watchlist,
} from './types'

class ShellState {
  status = $state<StatusResponse | null>(null)
  watchlists = $state<Watchlist[]>([])
  targets = $state<TargetSummary[]>([])
  counts = $state<EntryCounts>({ unread: 0, starred: 0, total: 0 })
  refreshToken = $state(0)

  async load() {
    const [st, wls, tgts] = await Promise.all([
      api.getStatus(),
      api.listWatchlists(),
      api.listTargets(),
    ])
    this.status = st
    this.counts = st.counts
    this.watchlists = wls
    this.targets = tgts
  }

  async refreshWatchlists() {
    try {
      this.watchlists = await api.listWatchlists()
    } catch {
      // ignore transient background count sync failures
    }
  }

  async reloadWatchlistsAndStatus() {
    const [st, wls] = await Promise.all([api.getStatus(), api.listWatchlists()])
    this.status = st
    this.counts = st.counts
    this.watchlists = wls
  }

  setCounts(next: EntryCounts) {
    this.counts = next
  }

  triggerRefresh() {
    this.refreshToken += 1
    this.refreshWatchlists()
  }
}

export const shell = new ShellState()
