import { describe, expect, it, vi } from 'vitest'
import {
  ENTRIES_DEP,
  ENTRY_DEP,
  loadEntriesPage,
  loadEntryDetail,
} from './entries-load'
import { makeEntry } from './test-fixtures'

describe('entries load helpers', () => {
  it('registers ENTRIES_DEP and fetches entries using SvelteKit fetch', async () => {
    const page = {
      entries: [makeEntry({ id: 1 })],
      total_matching: 1,
      counts: { unread: 1, starred: 0, total: 1 },
      limit: 100,
      offset: 0,
    }
    const fetchMock = vi
      .fn<typeof fetch>()
      .mockResolvedValue(new Response(JSON.stringify(page), { status: 200 }))
    const depends = vi.fn()

    const result = await loadEntriesPage(
      {
        url: new URL('http://localhost/watchlists/3/starred?q=4k'),
        fetch: fetchMock,
        depends,
      },
      { kind: 'watchlist', id: 3 },
      'starred',
    )

    expect(depends).toHaveBeenCalledWith(ENTRIES_DEP)
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/v1/watchlists/3/entries/starred?q=4k&limit=100&offset=0',
      expect.any(Object),
    )
    expect(result.error).toBeNull()
    expect(result.page).toEqual(page)
  })

  it('returns error message instead of throwing when entry fetch fails', async () => {
    const fetchMock = vi
      .fn<typeof fetch>()
      .mockResolvedValue(new Response('Not found', { status: 404 }))
    const depends = vi.fn()

    const result = await loadEntryDetail({ fetch: fetchMock, depends }, 999)

    expect(depends).toHaveBeenCalledWith(ENTRY_DEP)
    expect(result.entry).toBeNull()
    expect(result.error).toBe('Not found')
  })
})
