import { fireEvent, render, screen, waitFor } from '@testing-library/svelte'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { api } from '../api'
import { makeEntry, makeTarget } from '../test-fixtures'
import EntryDetailView from './EntryDetailView.svelte'

describe('EntryDetailView', () => {
  afterEach(() => {
    vi.restoreAllMocks()
  })

  it('uses context-preserving backHref and supports Escape, m, and s keyboard shortcuts', async () => {
    const entry = makeEntry({
      id: 42,
      title: 'Debian 13 ISO',
      is_read: false,
      is_starred: false,
    })
    vi.spyOn(api, 'getEntry').mockResolvedValue(entry)
    const updateMock = vi
      .spyOn(api, 'updateEntry')
      .mockResolvedValueOnce({
        entry: { ...entry, is_read: true },
        counts: { unread: 0, starred: 0, total: 1 },
      })
      .mockResolvedValueOnce({
        entry: { ...entry, is_read: true, is_starred: true },
        counts: { unread: 0, starred: 1, total: 1 },
      })
    const onNavigate = vi.fn()

    render(EntryDetailView, {
      props: {
        entryId: 42,
        backHref: '/tags/linux/starred?q=debian',
        targets: [makeTarget()],
        onCountsChange: vi.fn(),
        onWatchlistsRefresh: vi.fn(),
        onNavigate,
      },
    })

    expect(
      await screen.findByRole('heading', { name: 'Debian 13 ISO' }),
    ).toBeInTheDocument()
    expect(screen.getByRole('link', { name: '← Back' })).toHaveAttribute(
      'href',
      '/tags/linux/starred?q=debian',
    )

    await fireEvent.keyDown(window, { key: 'm' })
    await waitFor(() => {
      expect(updateMock).toHaveBeenCalledWith(42, { is_read: true })
    })

    await fireEvent.keyDown(window, { key: 's' })
    await waitFor(() => {
      expect(updateMock).toHaveBeenCalledWith(42, { is_starred: true })
    })

    await fireEvent.keyDown(window, { key: 'Escape' })
    expect(onNavigate).toHaveBeenCalledWith('/tags/linux/starred?q=debian')
  })

  it('displays an inline error banner when toggling read fails instead of hiding the entry', async () => {
    const entry = makeEntry({ id: 7, title: 'Arch ISO', is_read: false })
    vi.spyOn(api, 'getEntry').mockResolvedValue(entry)
    vi.spyOn(api, 'updateEntry').mockRejectedValue(
      new Error('Database unavailable'),
    )

    render(EntryDetailView, {
      props: {
        entryId: 7,
        targets: [],
        onCountsChange: vi.fn(),
        onWatchlistsRefresh: vi.fn(),
      },
    })

    expect(
      await screen.findByRole('heading', { name: 'Arch ISO' }),
    ).toBeInTheDocument()
    await fireEvent.click(screen.getByRole('button', { name: 'Mark Read' }))

    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Database unavailable',
    )
    expect(
      screen.getByRole('heading', { name: 'Arch ISO' }),
    ).toBeInTheDocument()
  })
})
