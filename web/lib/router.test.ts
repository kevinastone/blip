import { describe, expect, it } from 'vitest'
import { buildEntriesHref, parseLocation } from './router.svelte'

describe('parseLocation', () => {
  it('parses watchlists and entry detail routes', () => {
    expect(parseLocation('/watchlists', '')).toEqual({ name: 'watchlists' })
    expect(parseLocation('/watchlists/', '')).toEqual({ name: 'watchlists' })
    expect(parseLocation('/entries/42', '')).toEqual({ name: 'entry', id: 42 })
    expect(parseLocation('/entries/42/', '')).toEqual({ name: 'entry', id: 42 })
  })

  it('defaults root to unread entries with limit 100 and offset 0', () => {
    expect(parseLocation('/', '')).toEqual({
      name: 'entries',
      query: {
        status: 'unread',
        starred: false,
        watchlist_id: null,
        tag: '',
        q: '',
        sort: null,
        limit: 100,
        offset: 0,
      },
    })
  })

  it('defaults status to all when starred=true without explicit status', () => {
    const route = parseLocation('/', '?starred=true')
    expect(route).toMatchObject({
      name: 'entries',
      query: { status: 'all', starred: true },
    })

    const explicit = parseLocation('/', '?starred=1&status=unread')
    expect(explicit).toMatchObject({
      name: 'entries',
      query: { status: 'unread', starred: true },
    })
  })

  it('normalizes sort aliases and clamps invalid limit/offset/watchlist_id', () => {
    const route = parseLocation(
      '/',
      '?status=read&watchlist_id=7&tag=tv&q=hello&sort=published_asc&limit=9999&offset=-5',
    )
    expect(route).toEqual({
      name: 'entries',
      query: {
        status: 'read',
        starred: false,
        watchlist_id: 7,
        tag: 'tv',
        q: 'hello',
        sort: 'oldest',
        limit: 500,
        offset: 0,
      },
    })

    const badWl = parseLocation('/', '?watchlist_id=0&sort=discovered_desc')
    expect(badWl).toMatchObject({
      name: 'entries',
      query: { watchlist_id: null, sort: 'discovered_newest' },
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

  it('round-trips cleanly with parseLocation', () => {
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
    expect(parseLocation(url.pathname, url.search)).toEqual({
      name: 'entries',
      query: {
        status: 'all',
        starred: false,
        watchlist_id: 3,
        tag: 'linux',
        q: 'nixos',
        sort: 'discovered_oldest',
        limit: 25,
        offset: 50,
      },
    })
  })
})
