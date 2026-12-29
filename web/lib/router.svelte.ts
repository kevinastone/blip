import type { EntriesQuery, EntrySortOrder, EntryStatusFilter } from './types'

export type Route =
  | { name: 'entries'; query: EntriesQuery }
  | { name: 'entry'; id: number }
  | { name: 'watchlists' }

function parseStatus(raw: string | null, starred: boolean): EntryStatusFilter {
  if (starred && raw === null) return 'all'
  const lower = raw?.trim().toLowerCase()
  if (lower === 'read') return 'read'
  if (lower === 'all') return 'all'
  return 'unread'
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

export function parseLocation(pathname: string, search: string): Route {
  if (pathname === '/watchlists' || pathname === '/watchlists/') {
    return { name: 'watchlists' }
  }

  const entryMatch = /^\/entries\/(\d+)\/?$/.exec(pathname)
  if (entryMatch) {
    return { name: 'entry', id: Number(entryMatch[1]) }
  }

  const params = new URLSearchParams(search)
  const starredRaw = params.get('starred')
  const starred = starredRaw === 'true' || starredRaw === '1'
  const status = parseStatus(params.get('status'), starred)
  const wlRaw = params.get('watchlist_id')?.trim()
  const wlNum = wlRaw ? Number(wlRaw) : NaN
  const watchlist_id = Number.isInteger(wlNum) && wlNum > 0 ? wlNum : null
  const tag = params.get('tag')?.trim() ?? ''
  const q = params.get('q')?.trim() ?? ''
  const sort = parseSort(params.get('sort'))
  const limitRaw = Number(params.get('limit'))
  const limit =
    Number.isInteger(limitRaw) && limitRaw >= 1 ? Math.min(limitRaw, 500) : 100
  const offsetRaw = Number(params.get('offset'))
  const offset = Number.isInteger(offsetRaw) && offsetRaw >= 0 ? offsetRaw : 0

  return {
    name: 'entries',
    query: { status, starred, watchlist_id, tag, q, sort, limit, offset },
  }
}

export function buildEntriesHref(
  query: Partial<EntriesQuery>,
  defaultSort?: EntrySortOrder,
): string {
  const params = new URLSearchParams()
  params.set('status', query.status ?? 'unread')
  if (query.starred) params.set('starred', 'true')
  if (query.watchlist_id !== null && query.watchlist_id !== undefined) {
    params.set('watchlist_id', String(query.watchlist_id))
  }
  if (query.tag) params.set('tag', query.tag)
  if (query.q) params.set('q', query.q)
  if (query.sort && query.sort !== defaultSort) params.set('sort', query.sort)
  if (query.limit && query.limit !== 100)
    params.set('limit', String(query.limit))
  if (query.offset && query.offset > 0)
    params.set('offset', String(query.offset))
  return `/?${params.toString()}`
}

class Router {
  current = $state<Route>(
    parseLocation(window.location.pathname, window.location.search),
  )

  constructor() {
    window.addEventListener('popstate', () => {
      this.current = parseLocation(
        window.location.pathname,
        window.location.search,
      )
    })
  }

  navigate(href: string, replace = false) {
    const url = new URL(href, window.location.origin)
    if (replace) {
      window.history.replaceState(null, '', url.pathname + url.search)
    } else {
      window.history.pushState(null, '', url.pathname + url.search)
    }
    this.current = parseLocation(url.pathname, url.search)
  }

  handleLinkClick = (ev: MouseEvent) => {
    if (
      ev.defaultPrevented ||
      ev.button !== 0 ||
      ev.metaKey ||
      ev.ctrlKey ||
      ev.shiftKey ||
      ev.altKey
    ) {
      return
    }
    const anchor = (ev.target as HTMLElement | null)?.closest('a')
    if (!anchor) return
    if (anchor.target && anchor.target !== '_self') return
    if (anchor.hasAttribute('download')) return
    const href = anchor.getAttribute('href')
    if (!href?.startsWith('/')) return
    ev.preventDefault()
    this.navigate(href)
  }
}

export const router = new Router()
