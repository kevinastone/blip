import { resolve } from '$app/paths'
import type {
  EntriesQuery,
  EntryScope,
  EntrySortOrder,
  EntryView,
} from './types'

export type NavSection = EntryView | 'watchlists'

export interface NavItem {
  id: NavSection
  label: string
  href: string
  countKey?: 'unread' | 'starred'
}

export const DEFAULT_ENTRIES_LIMIT = 100
export const MAX_ENTRIES_LIMIT = 500

export interface EntryViewMeta {
  id: EntryView
  label: string
  pageTitle: string
  scopeTitleSuffix: string | null
}

export const ENTRY_VIEWS: Record<EntryView, EntryViewMeta> = {
  unread: {
    id: 'unread',
    label: 'Unread',
    pageTitle: 'Unread',
    scopeTitleSuffix: null,
  },
  starred: {
    id: 'starred',
    label: 'Starred',
    pageTitle: 'Starred Releases',
    scopeTitleSuffix: 'Starred',
  },
  all: {
    id: 'all',
    label: 'All',
    pageTitle: 'All Releases',
    scopeTitleSuffix: 'All',
  },
}

export const ENTRY_VIEW_LIST: readonly EntryViewMeta[] = [
  ENTRY_VIEWS.unread,
  ENTRY_VIEWS.starred,
  ENTRY_VIEWS.all,
]

export function globalEntriesTitle(
  view: EntryView,
  unreadCount: number,
): string {
  const { pageTitle } = ENTRY_VIEWS[view]
  return view === 'unread' ? `${pageTitle} (${unreadCount})` : pageTitle
}

export function scopedEntriesTitle(
  scopeLabel: string,
  view: EntryView,
): string {
  const { scopeTitleSuffix } = ENTRY_VIEWS[view]
  return scopeTitleSuffix ? `${scopeLabel} · ${scopeTitleSuffix}` : scopeLabel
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

function normalizeScope(scope: EntryScope): EntryScope {
  switch (scope.kind) {
    case 'watchlist':
      return Number.isInteger(scope.id) && scope.id > 0
        ? { kind: 'watchlist', id: scope.id }
        : { kind: 'all' }
    case 'tag': {
      const trimmed = scope.tag.trim()
      return trimmed ? { kind: 'tag', tag: trimmed } : { kind: 'all' }
    }
    case 'all':
      return { kind: 'all' }
  }
}

export function parseEntriesQuery(
  params: Pick<URLSearchParams, 'get'>,
  scope: EntryScope = { kind: 'all' },
  routeView?: 'all' | 'starred',
): EntriesQuery {
  const view: EntryView = routeView ?? 'unread'
  const q = params.get('q')?.trim() ?? ''
  const sort = parseSort(params.get('sort'))
  const limitRaw = Number(params.get('limit'))
  const limit =
    Number.isInteger(limitRaw) && limitRaw >= 1
      ? Math.min(limitRaw, MAX_ENTRIES_LIMIT)
      : DEFAULT_ENTRIES_LIMIT
  const offsetRaw = Number(params.get('offset'))
  const offset = Number.isInteger(offsetRaw) && offsetRaw >= 0 ? offsetRaw : 0

  return {
    scope: normalizeScope(scope),
    view,
    q,
    sort,
    limit,
    offset,
  }
}

function resolveEntriesPath(scope: EntryScope, view: EntryView): string {
  const routeView = view === 'unread' ? undefined : view
  const normalized = normalizeScope(scope)

  switch (normalized.kind) {
    case 'watchlist':
      return resolve('/watchlists/[id=id]/[[view=view]]', {
        id: normalized.id,
        view: routeView,
      })
    case 'tag':
      return resolve('/tags/[tag]/[[view=view]]', {
        tag: encodeURIComponent(normalized.tag),
        view: routeView,
      })
    case 'all':
      return resolve('/[[view=view]]', { view: routeView })
  }
}

export const routes = {
  entries(
    query: Partial<EntriesQuery> = {},
    defaultSort?: EntrySortOrder,
  ): string {
    const scope = query.scope ?? { kind: 'all' }
    const view = query.view ?? 'unread'
    const path = resolveEntriesPath(scope, view)

    const params = new URLSearchParams()
    if (query.q) params.set('q', query.q)
    if (query.sort && query.sort !== defaultSort) {
      params.set('sort', query.sort)
    }
    if (query.limit && query.limit !== DEFAULT_ENTRIES_LIMIT) {
      params.set('limit', String(query.limit))
    }
    if (query.offset && query.offset > 0) {
      params.set('offset', String(query.offset))
    }

    const qs = params.toString()
    return qs ? `${path}?${qs}` : path
  },

  entry(id: number): string {
    return resolve('/entries/[id=id]', { id })
  },

  watchlists(): string {
    return resolve('/watchlists')
  },
}

export function getNavItems(): readonly NavItem[] {
  return [
    {
      id: 'unread',
      label: 'Unread',
      href: routes.entries({ view: 'unread' }),
      countKey: 'unread',
    },
    {
      id: 'starred',
      label: 'Starred',
      href: routes.entries({ view: 'starred' }),
      countKey: 'starred',
    },
    {
      id: 'all',
      label: 'All',
      href: routes.entries({ view: 'all' }),
    },
    {
      id: 'watchlists',
      label: 'Watchlists',
      href: routes.watchlists(),
    },
  ]
}

export function isEntriesRouteId(routeId: string | null | undefined): boolean {
  return (
    routeId === '/[[view=view]]' ||
    routeId === '/tags/[tag]/[[view=view]]' ||
    routeId === '/watchlists/[id=id]/[[view=view]]'
  )
}

export function activeNavFor(
  routeId: string | null,
  params: { view?: 'all' | 'starred' } = {},
): NavSection {
  switch (routeId) {
    case '/watchlists':
      return 'watchlists'
    case '/entries/[id=id]':
      return 'all'
    case '/[[view=view]]':
    case '/tags/[tag]/[[view=view]]':
    case '/watchlists/[id=id]/[[view=view]]':
      return params.view ?? 'unread'
    default:
      return 'unread'
  }
}
