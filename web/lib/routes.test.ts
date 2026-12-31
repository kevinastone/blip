import { describe, expect, it } from 'vitest'
import {
  activeNavFor,
  getNavItems,
  globalEntriesTitle,
  isEntriesRouteId,
  parseEntriesQuery,
  routes,
  scopedEntriesTitle,
} from './routes'

describe('parseEntriesQuery', () => {
  it('defaults empty params and scope to unread entries with limit 100 and offset 0', () => {
    expect(parseEntriesQuery(new URLSearchParams(''))).toEqual({
      scope: { kind: 'all' },
      view: 'unread',
      q: '',
      sort: null,
      limit: 100,
      offset: 0,
    })
  })

  it('derives scope and view from route params', () => {
    expect(
      parseEntriesQuery(new URLSearchParams(''), { kind: 'all' }, 'starred'),
    ).toMatchObject({
      scope: { kind: 'all' },
      view: 'starred',
    })

    expect(
      parseEntriesQuery(
        new URLSearchParams(''),
        { kind: 'watchlist', id: 3 },
        'all',
      ),
    ).toMatchObject({
      scope: { kind: 'watchlist', id: 3 },
      view: 'all',
    })

    expect(
      parseEntriesQuery(
        new URLSearchParams(''),
        { kind: 'tag', tag: ' movies ' },
        'starred',
      ),
    ).toMatchObject({
      scope: { kind: 'tag', tag: 'movies' },
      view: 'starred',
    })
  })

  it('normalizes sort aliases, invalid scopes, and clamps limit/offset', () => {
    expect(
      parseEntriesQuery(
        new URLSearchParams('q=hello&sort=published_asc&limit=9999&offset=-5'),
        { kind: 'watchlist', id: 7 },
        'all',
      ),
    ).toEqual({
      scope: { kind: 'watchlist', id: 7 },
      view: 'all',
      q: 'hello',
      sort: 'oldest',
      limit: 500,
      offset: 0,
    })

    expect(
      parseEntriesQuery(new URLSearchParams('sort=discovered_desc'), {
        kind: 'watchlist',
        id: 0,
      }),
    ).toMatchObject({
      scope: { kind: 'all' },
      sort: 'discovered_newest',
    })

    expect(
      parseEntriesQuery(new URLSearchParams(''), { kind: 'tag', tag: '   ' }),
    ).toMatchObject({
      scope: { kind: 'all' },
    })
  })
})

describe('routes', () => {
  it('builds hierarchical paths for watchlists, tags, and view sub-resources', () => {
    expect(routes.entries({ view: 'unread' })).toBe('/')
    expect(routes.entries({ view: 'all' })).toBe('/all')
    expect(routes.entries({ view: 'starred' })).toBe('/starred')

    expect(
      routes.entries({ scope: { kind: 'watchlist', id: 1 }, view: 'unread' }),
    ).toBe('/watchlists/1')
    expect(
      routes.entries({ scope: { kind: 'watchlist', id: 1 }, view: 'all' }),
    ).toBe('/watchlists/1/all')
    expect(
      routes.entries({ scope: { kind: 'watchlist', id: 3 }, view: 'starred' }),
    ).toBe('/watchlists/3/starred')

    expect(
      routes.entries({ scope: { kind: 'tag', tag: 'movies' }, view: 'unread' }),
    ).toBe('/tags/movies')
    expect(
      routes.entries({ scope: { kind: 'tag', tag: 'movies' }, view: 'all' }),
    ).toBe('/tags/movies/all')
    expect(
      routes.entries({
        scope: { kind: 'tag', tag: 'sci-fi & fantasy' },
        view: 'starred',
      }),
    ).toBe('/tags/sci-fi%20%26%20fantasy/starred')

    expect(routes.entry(42)).toBe('/entries/42')
    expect(routes.watchlists()).toBe('/watchlists')
  })

  it('keeps q, sort, limit, and offset in query params and omits defaults', () => {
    expect(
      routes.entries(
        {
          scope: { kind: 'watchlist', id: 2 },
          view: 'unread',
          sort: 'newest',
          limit: 100,
          offset: 0,
        },
        'newest',
      ),
    ).toBe('/watchlists/2')

    expect(
      routes.entries(
        {
          scope: { kind: 'tag', tag: 'movies' },
          view: 'starred',
          q: '4k',
          sort: 'oldest',
          limit: 50,
          offset: 50,
        },
        'newest',
      ),
    ).toBe('/tags/movies/starred?q=4k&sort=oldest&limit=50&offset=50')
  })

  it('round-trips cleanly with parseEntriesQuery', () => {
    const href = routes.entries(
      {
        scope: { kind: 'watchlist', id: 3 },
        view: 'all',
        q: 'nixos',
        sort: 'discovered_oldest',
        limit: 25,
        offset: 50,
      },
      'newest',
    )
    const url = new URL(href, 'http://localhost')
    expect(url.pathname).toBe('/watchlists/3/all')
    expect(
      parseEntriesQuery(url.searchParams, { kind: 'watchlist', id: 3 }, 'all'),
    ).toEqual({
      scope: { kind: 'watchlist', id: 3 },
      view: 'all',
      q: 'nixos',
      sort: 'discovered_oldest',
      limit: 25,
      offset: 50,
    })
  })
})

describe('navigation helpers', () => {
  it('resolves topbar nav items', () => {
    expect(getNavItems()).toEqual([
      { id: 'unread', label: 'Unread', href: '/', countKey: 'unread' },
      {
        id: 'starred',
        label: 'Starred',
        href: '/starred',
        countKey: 'starred',
      },
      { id: 'all', label: 'All', href: '/all' },
      { id: 'watchlists', label: 'Watchlists', href: '/watchlists' },
    ])
  })

  it('maps route IDs and params to active nav section without pathname ambiguity', () => {
    expect(activeNavFor('/[[view=view]]', {})).toBe('unread')
    expect(activeNavFor('/[[view=view]]', { view: 'starred' })).toBe('starred')
    expect(activeNavFor('/[[view=view]]', { view: 'all' })).toBe('all')
    expect(activeNavFor('/tags/[tag]/[[view=view]]', {})).toBe('unread')
    expect(activeNavFor('/tags/[tag]/[[view=view]]', { view: 'starred' })).toBe(
      'starred',
    )
    expect(activeNavFor('/watchlists/[id=id]/[[view=view]]', {})).toBe('unread')
    expect(
      activeNavFor('/watchlists/[id=id]/[[view=view]]', { view: 'starred' }),
    ).toBe('starred')
    expect(
      activeNavFor('/watchlists/[id=id]/[[view=view]]', { view: 'all' }),
    ).toBe('all')
    expect(activeNavFor('/watchlists', {})).toBe('watchlists')
    expect(activeNavFor('/entries/[id=id]', {})).toBe('all')
    expect(activeNavFor(null, {})).toBe('unread')
  })

  it('formats global and scoped entry page titles uniformly from ENTRY_VIEWS', () => {
    expect(globalEntriesTitle('unread', 12)).toBe('Unread (12)')
    expect(globalEntriesTitle('starred', 12)).toBe('Starred Releases')
    expect(globalEntriesTitle('all', 12)).toBe('All Releases')

    expect(scopedEntriesTitle('Ubuntu', 'unread')).toBe('Ubuntu')
    expect(scopedEntriesTitle('Ubuntu', 'starred')).toBe('Ubuntu · Starred')
    expect(scopedEntriesTitle('#movies', 'all')).toBe('#movies · All')
  })

  it('identifies entries route IDs for back-navigation tracking', () => {
    expect(isEntriesRouteId('/[[view=view]]')).toBe(true)
    expect(isEntriesRouteId('/tags/[tag]/[[view=view]]')).toBe(true)
    expect(isEntriesRouteId('/watchlists/[id=id]/[[view=view]]')).toBe(true)
    expect(isEntriesRouteId('/entries/[id=id]')).toBe(false)
    expect(isEntriesRouteId('/watchlists')).toBe(false)
    expect(isEntriesRouteId(null)).toBe(false)
  })
})
