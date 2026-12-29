import type { EntriesQuery, EntrySortOrder, EntryStatusFilter } from './types'

export interface EntriesRouteScope {
  watchlistId?: number
  tag?: string
  view?: 'all' | 'starred'
}

function parseSort(raw: string | null): EntrySortOrder | null {
  switch (raw?.trim().toLowerCase()) {
    case 'newest':
    case 'published_desc':
    case 'desc':
      return 'newest'
    case 'oldest':
    case 'published_asc':
    case 'asc':
      return 'oldest'
    case 'discovered_newest':
    case 'discovered_desc':
      return 'discovered_newest'
    case 'discovered_oldest':
    case 'discovered_asc':
      return 'discovered_oldest'
    default:
      return null
  }
}

export function parseEntriesQuery(
  params: Pick<URLSearchParams, 'get'>,
  scope: EntriesRouteScope = {},
): EntriesQuery {
  const starred = scope.view === 'starred'
  const status: EntryStatusFilter =
    starred || scope.view === 'all' ? 'all' : 'unread'
  const watchlist_id =
    scope.watchlistId !== undefined &&
    Number.isInteger(scope.watchlistId) &&
    scope.watchlistId > 0
      ? scope.watchlistId
      : null
  const tag = scope.tag?.trim() ?? ''
  const q = params.get('q')?.trim() ?? ''
  const sort = parseSort(params.get('sort'))
  const limitRaw = Number(params.get('limit'))
  const limit =
    Number.isInteger(limitRaw) && limitRaw >= 1 ? Math.min(limitRaw, 500) : 100
  const offsetRaw = Number(params.get('offset'))
  const offset = Number.isInteger(offsetRaw) && offsetRaw >= 0 ? offsetRaw : 0

  return { status, starred, watchlist_id, tag, q, sort, limit, offset }
}

export function buildEntriesHref(
  query: Partial<EntriesQuery>,
  defaultSort?: EntrySortOrder,
): string {
  let path = ''
  if (query.watchlist_id !== null && query.watchlist_id !== undefined) {
    path = `/watchlists/${query.watchlist_id}`
  } else if (query.tag) {
    path = `/tags/${encodeURIComponent(query.tag)}`
  }

  if (query.starred) {
    path += '/starred'
  } else if (query.status === 'all') {
    path += '/all'
  }

  if (!path) path = '/'

  const params = new URLSearchParams()
  if (query.q) params.set('q', query.q)
  if (query.sort && query.sort !== defaultSort) params.set('sort', query.sort)
  if (query.limit && query.limit !== 100)
    params.set('limit', String(query.limit))
  if (query.offset && query.offset > 0)
    params.set('offset', String(query.offset))

  const qs = params.toString()
  return qs ? `${path}?${qs}` : path
}
