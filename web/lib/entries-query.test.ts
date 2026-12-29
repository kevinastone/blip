import { describe, expect, it } from 'vitest'
import { buildEntriesHref, parseEntriesQuery } from './entries-query'

describe('parseEntriesQuery', () => {
  it('defaults empty params to unread entries with limit 100 and offset 0', () => {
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

  it('defaults status to all when starred=true without explicit status', () => {
    expect(
      parseEntriesQuery(new URLSearchParams('starred=true')),
    ).toMatchObject({
      status: 'all',
      starred: true,
    })

    expect(
      parseEntriesQuery(new URLSearchParams('starred=1&status=unread')),
    ).toMatchObject({
      status: 'unread',
      starred: true,
    })
  })

  it('normalizes sort aliases and clamps invalid limit/offset/watchlist_id', () => {
    expect(
      parseEntriesQuery(
        new URLSearchParams(
          'status=read&watchlist_id=7&tag=tv&q=hello&sort=published_asc&limit=9999&offset=-5',
        ),
      ),
    ).toEqual({
      status: 'read',
      starred: false,
      watchlist_id: 7,
      tag: 'tv',
      q: 'hello',
      sort: 'oldest',
      limit: 500,
      offset: 0,
    })

    expect(
      parseEntriesQuery(
        new URLSearchParams('watchlist_id=0&sort=discovered_desc'),
      ),
    ).toMatchObject({
      watchlist_id: null,
      sort: 'discovered_newest',
    })
  })
})

describe('buildEntriesHref', () => {
  it('omits defaults (defaultSort, limit 100, offset 0) and preserves active filters', () => {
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
    ).toBe('/?status=unread&watchlist_id=2')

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
    ).toBe(
      '/?status=all&starred=true&tag=movies&q=4k&sort=oldest&limit=50&offset=50',
    )
  })

  it('round-trips cleanly with parseEntriesQuery', () => {
    const href = buildEntriesHref(
      {
        status: 'all',
        watchlist_id: 3,
        tag: 'linux',
        q: 'nixos',
        sort: 'discovered_oldest',
        limit: 25,
        offset: 50,
      },
      'newest',
    )
    const url = new URL(href, 'http://localhost')
    expect(parseEntriesQuery(url.searchParams)).toEqual({
      status: 'all',
      starred: false,
      watchlist_id: 3,
      tag: 'linux',
      q: 'nixos',
      sort: 'discovered_oldest',
      limit: 25,
      offset: 50,
    })
  })
})
