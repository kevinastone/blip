import { fireEvent, render, screen, waitFor } from '@testing-library/svelte'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { api } from '../api'
import { makeStatus, makeWatchlist } from '../test-fixtures'
import WatchlistsView from './WatchlistsView.svelte'

describe('WatchlistsView', () => {
  afterEach(() => {
    vi.restoreAllMocks()
  })

  it('shows CONFIG badge and disables Edit/Delete for config-managed watchlists', () => {
    const configWl = makeWatchlist({
      id: 1,
      title: 'Managed Feed',
      managed_by_config: true,
    })
    const adHocWl = makeWatchlist({
      id: 2,
      title: 'Ad-hoc Feed',
      managed_by_config: false,
    })

    render(WatchlistsView, {
      props: {
        status: makeStatus({ reconcile_mode: 'merge' }),
        watchlists: [configWl, adHocWl],
        onChanged: vi.fn().mockResolvedValue(undefined),
      },
    })

    expect(screen.getByText('CONFIG')).toBeInTheDocument()
    expect(screen.getByRole('link', { name: 'Managed Feed' })).toHaveAttribute(
      'href',
      '/watchlists/1',
    )
    expect(screen.getByRole('link', { name: 'Ad-hoc Feed' })).toHaveAttribute(
      'href',
      '/watchlists/2',
    )
    const editButtons = screen.getAllByRole('button', { name: 'Edit' })
    const deleteButtons = screen.getAllByRole('button', { name: 'Delete' })
    expect(editButtons[0]).toBeDisabled()
    expect(editButtons[1]).toBeEnabled()
    expect(deleteButtons[0]).toBeDisabled()
    expect(deleteButtons[1]).toBeEnabled()
  })

  it('hides the Add Watchlist form in strict reconcile mode', () => {
    render(WatchlistsView, {
      props: {
        status: makeStatus({ reconcile_mode: 'strict' }),
        watchlists: [makeWatchlist({ managed_by_config: true })],
        onChanged: vi.fn().mockResolvedValue(undefined),
      },
    })

    expect(
      screen.getByText(/GitOps Strict \(Read-Only Watchlists\)/),
    ).toBeInTheDocument()
    expect(
      screen.queryByRole('button', { name: /Add Watchlist/i }),
    ).not.toBeInTheDocument()
  })

  it('previews a feed URL and auto-fills title when empty', async () => {
    vi.spyOn(api, 'previewFeed').mockResolvedValue({
      title: 'Discovered Feed Title',
      entries: [
        {
          guid: 'g1',
          title: 'Sample Release 1080p',
          entry_url: 'https://example.com/1',
          download_url: 'magnet:?xt=urn:btih:1234',
          payload_kind: 'magnet',
          summary: null,
          infohash: '1234',
          published_at: '2026-12-29T12:00:00Z',
          size_bytes: 2_147_483_648,
          seeders: 15,
          peers: 2,
          category: 'TV',
        },
      ],
    })

    render(WatchlistsView, {
      props: {
        status: makeStatus(),
        watchlists: [],
        onChanged: vi.fn().mockResolvedValue(undefined),
      },
    })

    const urlInput = screen.getByLabelText(/Feed URL/i)
    await fireEvent.input(urlInput, {
      target: { value: 'https://feeds.example.com/rss.xml' },
    })
    await fireEvent.click(screen.getByRole('button', { name: /Preview/i }))

    expect(await screen.findByText('Sample Release 1080p')).toBeInTheDocument()
    expect(screen.getByLabelText(/Title/i)).toHaveValue('Discovered Feed Title')
  })

  it('validates poll interval >= 30 before calling createWatchlist', async () => {
    const createMock = vi.spyOn(api, 'createWatchlist')

    render(WatchlistsView, {
      props: {
        status: makeStatus(),
        watchlists: [],
        onChanged: vi.fn().mockResolvedValue(undefined),
      },
    })

    await fireEvent.input(screen.getByLabelText(/Feed URL/i), {
      target: { value: 'https://feeds.example.com/rss.xml' },
    })
    await fireEvent.input(screen.getByLabelText(/Poll Override/i), {
      target: { value: '10' },
    })
    const form = screen.getByLabelText(/Feed URL/i).closest('form')
    expect(form).not.toBeNull()
    if (form) await fireEvent.submit(form)

    expect(
      await screen.findByText(
        /Poll override must be an integer >= 30 seconds/i,
      ),
    ).toBeInTheDocument()
    expect(createMock).not.toHaveBeenCalled()
  })

  it('submits a valid new watchlist and triggers onChanged', async () => {
    const created = makeWatchlist({ id: 9, title: 'My Feed' })
    const createMock = vi
      .spyOn(api, 'createWatchlist')
      .mockResolvedValue(created)
    const onChanged = vi.fn().mockResolvedValue(undefined)

    render(WatchlistsView, {
      props: {
        status: makeStatus(),
        watchlists: [],
        onChanged,
      },
    })

    await fireEvent.input(screen.getByLabelText(/Feed URL/i), {
      target: { value: 'https://feeds.example.com/new.xml' },
    })
    await fireEvent.input(screen.getByLabelText(/Title/i), {
      target: { value: 'My Feed' },
    })
    const form = screen.getByLabelText(/Feed URL/i).closest('form')
    expect(form).not.toBeNull()
    if (form) await fireEvent.submit(form)

    await waitFor(() => {
      expect(createMock).toHaveBeenCalledWith({
        url: 'https://feeds.example.com/new.xml',
        title: 'My Feed',
        tag: null,
        poll_interval_secs: null,
        enabled: true,
      })
      expect(onChanged).toHaveBeenCalledTimes(1)
    })
  })
})
