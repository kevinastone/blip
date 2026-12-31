import { afterEach, describe, expect, it, vi } from 'vitest'
import { ApiError, api } from './api'

describe('api client', () => {
  afterEach(() => {
    vi.restoreAllMocks()
  })

  it('routes listEntries to resource/sub-resource paths and keeps q/sort/limit/offset in query params', async () => {
    const emptyPage = () =>
      new Response(
        JSON.stringify({
          entries: [],
          total_matching: 0,
          counts: { unread: 0, starred: 0, total: 0 },
        }),
        { status: 200 },
      )
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(async () => emptyPage())

    await api.listEntries({
      scope: { kind: 'watchlist', id: 2 },
      view: 'starred',
      q: 'nixos',
      sort: 'oldest',
      limit: 50,
      offset: 100,
    })

    await api.listEntries({
      scope: { kind: 'tag', tag: 'movies' },
      view: 'all',
      q: '',
      sort: null,
      limit: 100,
      offset: 0,
    })

    await api.listEntries({
      scope: { kind: 'all' },
      view: 'unread',
      q: '',
      sort: null,
      limit: 100,
      offset: 0,
    })

    expect(fetchMock).toHaveBeenCalledTimes(3)
    expect(fetchMock.mock.calls[0][0]).toBe(
      '/api/v1/watchlists/2/entries/starred?q=nixos&sort=oldest&limit=50&offset=100',
    )
    expect(fetchMock.mock.calls[1][0]).toBe(
      '/api/v1/tags/movies/entries/all?limit=100&offset=0',
    )
    expect(fetchMock.mock.calls[2][0]).toBe(
      '/api/v1/entries?limit=100&offset=0',
    )
  })

  it('routes bulkMarkRead to scoped watchlist/tag endpoints without scope fields in body', async () => {
    const ok = () =>
      new Response(
        JSON.stringify({
          marked_read: 1,
          counts: { unread: 0, starred: 0, total: 1 },
        }),
        { status: 200 },
      )
    const fetchMock = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementation(async () => ok())

    await api.bulkMarkRead({
      scope: { kind: 'watchlist', id: 4 },
      before_id: 25,
      query: 'iso',
    })
    await api.bulkMarkRead({
      scope: { kind: 'tag', tag: 'movies' },
      before_id: 10,
    })
    await api.bulkMarkRead({ before_id: 5 })

    expect(fetchMock.mock.calls[0][0]).toBe(
      '/api/v1/watchlists/4/entries/mark-read',
    )
    expect(JSON.parse(String(fetchMock.mock.calls[0][1]?.body))).toEqual({
      query: 'iso',
      before_id: 25,
    })
    expect(fetchMock.mock.calls[1][0]).toBe(
      '/api/v1/tags/movies/entries/mark-read',
    )
    expect(JSON.parse(String(fetchMock.mock.calls[1][1]?.body))).toEqual({
      before_id: 10,
    })
    expect(fetchMock.mock.calls[2][0]).toBe('/api/v1/entries/mark-read')
  })

  it('returns undefined for 204 No Content responses', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(
      new Response(null, { status: 204 }),
    )
    await expect(api.deleteWatchlist(5)).resolves.toBeUndefined()
  })

  it('throws ApiError with structured code and message on JSON error responses', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(
      new Response(
        JSON.stringify({
          error: {
            code: 'conflict',
            message: 'Watchlist is managed by config',
          },
        }),
        { status: 409 },
      ),
    )

    await expect(
      api.updateWatchlist(1, { title: 'Nope' }),
    ).rejects.toMatchObject({
      status: 409,
      code: 'conflict',
      message: 'Watchlist is managed by config',
    })
  })

  it('falls back to plain text body when error response is not JSON', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(
      new Response('Bad Gateway', { status: 502 }),
    )

    const err = await api.getStatus().catch((e) => e)
    expect(err).toBeInstanceOf(ApiError)
    expect(err.status).toBe(502)
    expect(err.message).toBe('Bad Gateway')
  })
})
