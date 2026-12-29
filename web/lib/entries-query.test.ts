import { describe, expect, it } from 'vitest'
import { buildEntriesHref, parseEntriesQuery } from './entries-query'

describe('parseEntriesQuery', () => {
  it('defaults empty params and scope to unread entries with limit 100 and offset 0', () => {
    expect(parseEntriesQuery(new URLSearchParams(''))).toEqual({
      status: 'unread',
      starred: false,
      watchlist_id: null,
      tag: '',
      q: '',
      sort: null,
      limit: 100,
      offset: 0,
    })
  })

  it('derives status, starred, watchlist_id, and tag from route scope', () => {
    expect(
      parseEntriesQuery(new URLSearchParams(''), { view: 'starred' }),
    ).toMatchObject({
      status: 'all',
      starred: true,
    })

    expect(
      parseEntriesQuery(new URLSearchParams(''), {
        watchlistId: 3,
        view: 'all',
      }),
    ).toMatchObject({
      status: 'all',
      starred: false,
      watchlist_id: 3,
    })

    expect(
      parseEntriesQuery(new URLSearchParams(''), {
        tag: 'movies',
        view: 'starred',
      }),
    ).toMatchObject({
      status: 'all',
      starred: true,
      tag: 'movies',
    })
  })

  it('normalizes sort aliases and clamps invalid limit/offset', () => {
    expect(
      parseEntriesQuery(
        new URLSearchParams('q=hello&sort=published_asc&limit=9999&offset=-5'),
        { watchlistId: 7, view: 'all' },
      ),
    ).toEqual({
      status: 'all',
      starred: false,
      watchlist_id: 7,
      tag: '',
      q: 'hello',
      sort: 'oldest',
      limit: 500,
      offset: 0,
    })

    expect(
      parseEntriesQuery(new URLSearchParams('sort=discovered_desc'), {
        watchlistId: 0,
      }),
    ).toMatchObject({
      watchlist_id: null,
      sort: 'discovered_newest',
    })
  })
})

describe('buildEntriesHref', () => {
  it('builds hierarchical paths for watchlists, tags, and view sub-resources', () => {
    expect(buildEntriesHref({ status: 'unread' })).toBe('/')
    expect(buildEntriesHref({ status: 'all' })).toBe('/all')
    expect(buildEntriesHref({ status: 'all', starred: true })).toBe('/starred')

    expect(buildEntriesHref({ status: 'unread', watchlist_id: 1 })).toBe(
      '/watchlists/1',
    )
    expect(buildEntriesHref({ status: 'all', watchlist_id: 1 })).toBe(
      '/watchlists/1/all',
    )
    expect(
      buildEntriesHref({ status: 'all', starred: true, watchlist_id: 3 }),
    ).toBe('/watchlists/3/starred')

    expect(buildEntriesHref({ status: 'unread', tag: 'movies' })).toBe(
      '/tags/movies',
    )
    expect(buildEntriesHref({ status: 'all', tag: 'movies' })).toBe(
      '/tags/movies/all',
    )
    expect(
      buildEntriesHref({ status: 'all', starred: true, tag: 'movies' }),
    ).toBe('/tags/movies/starred')
  })

  it('keeps q, sort, limit, and offset in query params and omits defaults', () => {
    expect(
      buildEntriesHref(
        {
          status: 'unread',
          watchlist_id: 2,
          sort: 'newest',
          limit: 100,
          offset: 0,
        },
        'newest',
      ),
    ).toBe('/watchlists/2')

    expect(
      buildEntriesHref(
        {
          status: 'all',
          starred: true,
          tag: 'movies',
          q: '4k',
          sort: 'oldest',
          limit: 50,
          offset: 50,
        },
        'newest',
      ),
    ).toBe('/tags/movies/starred?q=4k&sort=oldest&limit=50&offset=50')
  })

  it('round-trips cleanly with route scope and parseEntriesQuery', () => {
    const href = buildEntriesHref(
      {
        status: 'all',
        watchlist_id: 3,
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
      parseEntriesQuery(url.searchParams, { watchlistId: 3, view: 'all' }),
    ).toEqual({
      status: 'all',
      starred: false,
      watchlist_id: 3,
      tag: '',
      q: 'nixos',
      sort: 'discovered_oldest',
      limit: 25,
      offset: 50,
    })
  })
})
