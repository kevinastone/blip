import type {
  DispatchMutationResponse,
  EntriesQuery,
  Entry,
  EntryListPage,
  EntryMutationResponse,
  MarkReadResponse,
  ParsedFeed,
  StatusResponse,
  TargetSummary,
  Watchlist,
} from './types'

export class ApiError extends Error {
  status: number
  code?: string

  constructor(status: number, message: string, code?: string) {
    super(message)
    this.status = status
    this.code = code
  }
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const headers = new Headers(init?.headers)
  if (init?.body && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json')
  }

  const resp = await fetch(path, { ...init, headers })
  if (resp.status === 204) {
    return undefined as T
  }

  const text = await resp.text()
  let data: unknown = null
  if (text) {
    try {
      data = JSON.parse(text)
    } catch {
      data = null
    }
  }

  if (!resp.ok) {
    const errObj = (
      data as { error?: { code?: string; message?: string } } | null
    )?.error
    throw new ApiError(
      resp.status,
      errObj?.message || text || `Request failed (${resp.status})`,
      errObj?.code,
    )
  }

  return data as T
}

export const api = {
  getStatus: () => request<StatusResponse>('/api/v1/status'),

  listTargets: () => request<TargetSummary[]>('/api/v1/targets'),

  listWatchlists: () => request<Watchlist[]>('/api/v1/watchlists'),

  createWatchlist: (payload: {
    url: string
    title?: string | null
    tag?: string | null
    poll_interval_secs?: number | null
    enabled?: boolean
  }) =>
    request<Watchlist>('/api/v1/watchlists', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  updateWatchlist: (
    id: number,
    payload: {
      title?: string
      url?: string
      tag?: string | null
      poll_interval_secs?: number | null
      enabled?: boolean
    },
  ) =>
    request<Watchlist>(`/api/v1/watchlists/${id}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    }),

  deleteWatchlist: (id: number) =>
    request<void>(`/api/v1/watchlists/${id}`, { method: 'DELETE' }),

  refreshWatchlist: (id: number) =>
    request<{ queued: number }>(`/api/v1/watchlists/${id}/refresh`, {
      method: 'POST',
    }),

  refreshAllWatchlists: () =>
    request<{ queued: number }>('/api/v1/watchlists/refresh', {
      method: 'POST',
    }),

  previewFeed: (url: string) =>
    request<ParsedFeed>('/api/v1/watchlists/preview', {
      method: 'POST',
      body: JSON.stringify({ url }),
    }),

  listEntries: (query: EntriesQuery) => {
    const params = new URLSearchParams()
    params.set('status', query.status)
    if (query.starred) params.set('starred', 'true')
    if (query.watchlist_id !== null)
      params.set('watchlist_id', String(query.watchlist_id))
    if (query.tag) params.set('tag', query.tag)
    if (query.q) params.set('q', query.q)
    if (query.sort) params.set('sort', query.sort)
    params.set('limit', String(query.limit))
    params.set('offset', String(query.offset))
    return request<EntryListPage>(`/api/v1/entries?${params.toString()}`)
  },

  getEntry: (id: number) => request<Entry>(`/api/v1/entries/${id}`),

  updateEntry: (
    id: number,
    payload: { is_read?: boolean; is_starred?: boolean },
  ) =>
    request<EntryMutationResponse>(`/api/v1/entries/${id}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    }),

  dispatchEntry: (id: number, target_id: string) =>
    request<DispatchMutationResponse>(`/api/v1/entries/${id}/dispatch`, {
      method: 'POST',
      body: JSON.stringify({ target_id }),
    }),

  bulkMarkRead: (payload: {
    entry_ids?: number[]
    watchlist_id?: number
    tag?: string
    query?: string
    before_id?: number
  }) =>
    request<MarkReadResponse>('/api/v1/entries/mark-read', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
}
