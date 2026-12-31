import { fireEvent, render, screen, waitFor } from '@testing-library/svelte'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { api } from '../api'
import { makeEntry, makeTarget, makeWatchlist } from '../test-fixtures'
import type { EntriesQuery } from '../types'
import EntriesView from './EntriesView.svelte'

function baseQuery(overrides: Partial<EntriesQuery> = {}): EntriesQuery {
  return {
    scope: { kind: 'all' },
    view: 'unread',
    q: '',
    sort: null,
    limit: 100,
    offset: 0,
    ...overrides,
  }
}

describe('EntriesView', () => {
  afterEach(() => {
    vi.restoreAllMocks()
  })

  it('loads entries and preserves active watchlist filter on Unread/All toggle links', async () => {
    const entry = makeEntry({ id: 201, title: 'Ubuntu 26.04 LTS ISO' })
    const counts = { unread: 1, starred: 0, total: 5 }
    vi.spyOn(api, 'listEntries').mockResolvedValue({
      entries: [entry],
      total_matching: 1,
      counts,
      limit: 100,
      offset: 0,
    })

    const onCountsChange = vi.fn()
    render(EntriesView, {
      props: {
        query: baseQuery({
          view: 'unread',
          scope: { kind: 'watchlist', id: 2 },
        }),
        defaultSort: 'newest',
        watchlists: [makeWatchlist({ id: 2, title: 'Ubuntu' })],
        targets: [makeTarget()],
        refreshToken: 0,
        onCountsChange,
        onWatchlistsRefresh: vi.fn(),
      },
    })

    expect(
      await screen.findByRole('link', { name: 'Ubuntu 26.04 LTS ISO' }),
    ).toBeInTheDocument()
    expect(onCountsChange).toHaveBeenCalledWith(counts)

    expect(screen.getByRole('link', { name: 'Unread' })).toHaveAttribute(
      'href',
      '/watchlists/2',
    )
    expect(screen.getByRole('link', { name: 'Unread' })).toHaveAttribute(
      'aria-current',
      'page',
    )
    expect(screen.getByRole('link', { name: 'Starred' })).toHaveAttribute(
      'href',
      '/watchlists/2/starred',
    )
    expect(screen.getByRole('link', { name: 'All' })).toHaveAttribute(
      'href',
      '/watchlists/2/all',
    )
    expect(
      screen.queryByLabelText('Filter by watchlist'),
    ).not.toBeInTheDocument()
  })

  it('navigates to /tags/:tag when selecting a tag and back to / when clearing it', async () => {
    vi.spyOn(api, 'listEntries').mockResolvedValue({
      entries: [],
      total_matching: 0,
      counts: { unread: 0, starred: 0, total: 0 },
      limit: 100,
      offset: 0,
    })

    const onNavigate = vi.fn()
    render(EntriesView, {
      props: {
        query: baseQuery({ view: 'unread' }),
        defaultSort: 'newest',
        watchlists: [makeWatchlist({ id: 5, title: 'NixOS', tag: 'movies' })],
        targets: [],
        refreshToken: 0,
        onCountsChange: vi.fn(),
        onWatchlistsRefresh: vi.fn(),
        onNavigate,
      },
    })

    const select = screen.getByLabelText('Filter by tag')
    await fireEvent.change(select, { target: { value: 'movies' } })
    expect(onNavigate).toHaveBeenCalledWith('/tags/movies')

    await fireEvent.change(select, { target: { value: '' } })
    expect(onNavigate).toHaveBeenCalledWith('/')
  })

  it('sends active filter scope when clicking Mark visible read', async () => {
    const e1 = makeEntry({ id: 10, title: 'Release A', is_read: false })
    const e2 = makeEntry({ id: 25, title: 'Release B', is_read: false })
    vi.spyOn(api, 'listEntries').mockResolvedValue({
      entries: [e1, e2],
      total_matching: 2,
      counts: { unread: 2, starred: 0, total: 2 },
      limit: 100,
      offset: 0,
    })
    const bulkMock = vi.spyOn(api, 'bulkMarkRead').mockResolvedValue({
      marked_read: 2,
      counts: { unread: 0, starred: 0, total: 2 },
    })

    render(EntriesView, {
      props: {
        query: baseQuery({ scope: { kind: 'watchlist', id: 2 }, q: 'iso' }),
        defaultSort: 'newest',
        watchlists: [makeWatchlist({ id: 2, tag: 'linux' })],
        targets: [],
        refreshToken: 0,
        onCountsChange: vi.fn(),
        onWatchlistsRefresh: vi.fn(),
      },
    })

    await screen.findByRole('link', { name: 'Release A' })
    await fireEvent.click(
      screen.getByRole('button', { name: /Mark Matching Read/i }),
    )

    await waitFor(() => {
      expect(bulkMock).toHaveBeenCalledWith({
        before_id: 25,
        scope: { kind: 'watchlist', id: 2 },
        query: 'iso',
      })
    })
  })

  it('supports j/k/m/s keyboard shortcuts and ignores them while typing in search', async () => {
    const e1 = makeEntry({
      id: 1,
      title: 'First',
      is_read: false,
      is_starred: false,
    })
    const e2 = makeEntry({
      id: 2,
      title: 'Second',
      is_read: false,
      is_starred: false,
    })
    vi.spyOn(api, 'listEntries').mockResolvedValue({
      entries: [e1, e2],
      total_matching: 2,
      counts: { unread: 2, starred: 0, total: 2 },
      limit: 100,
      offset: 0,
    })
    const updateMock = vi.spyOn(api, 'updateEntry').mockResolvedValue({
      entry: { ...e2, is_read: true },
      counts: { unread: 1, starred: 0, total: 2 },
    })

    render(EntriesView, {
      props: {
        query: baseQuery(),
        defaultSort: 'newest',
        watchlists: [makeWatchlist()],
        targets: [],
        refreshToken: 0,
        onCountsChange: vi.fn(),
        onWatchlistsRefresh: vi.fn(),
      },
    })

    await screen.findByRole('link', { name: 'First' })

    // Typing 'm' inside the search box should NOT trigger mark-read
    const searchBox = screen.getByLabelText('Search releases')
    await fireEvent.keyDown(searchBox, { key: 'j' })
    await fireEvent.keyDown(searchBox, { key: 'm' })
    expect(updateMock).not.toHaveBeenCalled()

    // Pressing j twice focuses Second (id=2), then m toggles its read state
    await fireEvent.keyDown(window, { key: 'j' })
    await fireEvent.keyDown(window, { key: 'j' })
    await fireEvent.keyDown(window, { key: 'm' })

    await waitFor(() => {
      expect(updateMock).toHaveBeenCalledWith(2, { is_read: true })
    })
  })
})
