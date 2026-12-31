import type {
  DispatchMutationResponse,
  EntriesQuery,
  Entry,
  EntryListPage,
  EntryMutationResponse,
  EntryScope,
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

async function request<T>(
  path: string,
  init?: RequestInit,
  fetchFn: typeof fetch = fetch,
): Promise<T> {
  const headers = new Headers(init?.headers)
  if (init?.body && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json')
  }

  const resp = await fetchFn(path, { ...init, headers })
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

  listEntries: (query: EntriesQuery, fetchFn?: typeof fetch) => {
    let path: string
    switch (query.scope.kind) {
      case 'watchlist':
        path = `/api/v1/watchlists/${query.scope.id}/entries`
        break
      case 'tag':
        path = `/api/v1/tags/${encodeURIComponent(query.scope.tag)}/entries`
        break
      case 'all':
        path = '/api/v1/entries'
        break
    }

    if (query.view === 'starred') {
      path += '/starred'
    } else if (query.view === 'all') {
      path += '/all'
    }

    const params = new URLSearchParams()
    if (query.q) params.set('q', query.q)
    if (query.sort) params.set('sort', query.sort)
    params.set('limit', String(query.limit))
    params.set('offset', String(query.offset))
    return request<EntryListPage>(
      `${path}?${params.toString()}`,
      undefined,
      fetchFn,
    )
  },

  getEntry: (id: number, fetchFn?: typeof fetch) =>
    request<Entry>(`/api/v1/entries/${id}`, undefined, fetchFn),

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
    scope?: EntryScope
    entry_ids?: number[]
    query?: string
    before_id?: number
  }) => {
    const { scope, ...body } = payload
    let path = '/api/v1/entries/mark-read'
    if (scope?.kind === 'watchlist') {
      path = `/api/v1/watchlists/${scope.id}/entries/mark-read`
    } else if (scope?.kind === 'tag') {
      path = `/api/v1/tags/${encodeURIComponent(scope.tag)}/entries/mark-read`
    }
    return request<MarkReadResponse>(path, {
      method: 'POST',
      body: JSON.stringify(body),
    })
  },
}
