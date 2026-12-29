import { afterEach, describe, expect, it, vi } from 'vitest'
import { ApiError, api } from './api'

describe('api client', () => {
  afterEach(() => {
    vi.restoreAllMocks()
  })

  it('serializes listEntries query parameters cleanly', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(
      new Response(
        JSON.stringify({
          entries: [],
          total_matching: 0,
          counts: { unread: 0, starred: 0, total: 0 },
        }),
        { status: 200 },
      ),
    )

    await api.listEntries({
      status: 'unread',
      starred: true,
      watchlist_id: 2,
      tag: 'linux',
      q: 'nixos',
      sort: 'oldest',
      limit: 50,
      offset: 100,
    })

    expect(fetchMock).toHaveBeenCalledTimes(1)
    const [url] = fetchMock.mock.calls[0]
    expect(url).toBe(
      '/api/v1/entries?status=unread&starred=true&watchlist_id=2&tag=linux&q=nixos&sort=oldest&limit=50&offset=100',
    )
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
