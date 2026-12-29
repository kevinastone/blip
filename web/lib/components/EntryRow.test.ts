import { fireEvent, render, screen } from '@testing-library/svelte'
import { describe, expect, it, vi } from 'vitest'
import { makeEntry, makeTarget } from '../test-fixtures'
import EntryRow from './EntryRow.svelte'

describe('EntryRow', () => {
  it('renders title, external links, and only matching contextual dispatch targets', () => {
    const entry = makeEntry()
    const targets = [
      makeTarget({
        id: 'qbit',
        name: 'qBittorrent',
        payload_kinds: ['magnet'],
      }),
      makeTarget({ id: 'sab', name: 'SABnzbd', payload_kinds: ['nzb'] }),
    ]

    render(EntryRow, {
      props: {
        entry,
        targets,
        statusContext: 'unread',
        onToggleRead: vi.fn(),
        onToggleStar: vi.fn(),
        onDispatch: vi.fn(),
      },
    })

    expect(
      screen.getByRole('link', { name: 'NixOS 26.11 Minimal ISO' }),
    ).toHaveAttribute('href', '/entries/101')
    expect(screen.getByRole('link', { name: 'Linux ISOs' })).toHaveAttribute(
      'href',
      '/watchlists/1',
    )
    expect(screen.getByRole('link', { name: '#linux' })).toHaveAttribute(
      'href',
      '/tags/linux',
    )
    expect(screen.getByRole('link', { name: /Original/ })).toHaveAttribute(
      'href',
      'https://releases.example.com/nixos-26.11',
    )
    expect(screen.getByRole('link', { name: /Magnet/ })).toHaveAttribute(
      'href',
      'magnet:?xt=urn:btih:abcdef1234567890',
    )

    expect(
      screen.getByRole('button', { name: '→ qBittorrent' }),
    ).toBeInTheDocument()
    expect(
      screen.queryByRole('button', { name: /SABnzbd/ }),
    ).not.toBeInTheDocument()
  })

  it('invokes star, read, and dispatch callbacks on click', async () => {
    const entry = makeEntry({ is_read: false, is_starred: false })
    const onToggleRead = vi.fn()
    const onToggleStar = vi.fn()
    const onDispatch = vi.fn()

    render(EntryRow, {
      props: {
        entry,
        targets: [makeTarget()],
        statusContext: 'unread',
        onToggleRead,
        onToggleStar,
        onDispatch,
      },
    })

    await fireEvent.click(screen.getByRole('button', { name: 'Toggle star' }))
    expect(onToggleStar).toHaveBeenCalledWith(entry)

    await fireEvent.click(screen.getByRole('button', { name: 'Read' }))
    expect(onToggleRead).toHaveBeenCalledWith(entry)

    await fireEvent.click(screen.getByRole('button', { name: '→ qBittorrent' }))
    expect(onDispatch).toHaveBeenCalledWith(entry, 'qbit')
  })

  it('renders dispatch pending, ok, and error states', () => {
    const entry = makeEntry()
    const targets = [
      makeTarget({ id: 't1', name: 'Pending' }),
      makeTarget({ id: 't2', name: 'Done' }),
      makeTarget({ id: 't3', name: 'Broken' }),
    ]

    render(EntryRow, {
      props: {
        entry,
        targets,
        statusContext: 'unread',
        dispatchStates: {
          t1: { state: 'pending' },
          t2: { state: 'ok', message: 'Added to queue' },
          t3: { state: 'error', message: 'Connection refused' },
        },
        onToggleRead: vi.fn(),
        onToggleStar: vi.fn(),
        onDispatch: vi.fn(),
      },
    })

    expect(screen.getByRole('button', { name: 'Sending…' })).toBeDisabled()
    expect(screen.getByRole('button', { name: 'Sent ✓' })).toHaveAttribute(
      'title',
      'Added to queue',
    )
    expect(screen.getByRole('button', { name: 'Failed' })).toHaveAttribute(
      'title',
      'Connection refused',
    )
  })
})
