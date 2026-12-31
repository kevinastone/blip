import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  formatDefaultInterval,
  formatIntervalSecs,
  formatRelativeTime,
  formatSize,
  formatSwarm,
  matchingTargets,
  openLabel,
  pluralize,
  watchlistIntervalLabel,
} from './format'
import { makeEntry, makeTarget, makeWatchlist } from './test-fixtures'

describe('format helpers', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  it('formats byte sizes across binary units', () => {
    expect(formatSize(null)).toBeNull()
    expect(formatSize(0)).toBeNull()
    expect(formatSize(-10)).toBeNull()
    expect(formatSize(512)).toBe('512 B')
    expect(formatSize(2048)).toBe('2 KiB')
    expect(formatSize(5 * 1024 * 1024)).toBe('5.0 MiB')
    expect(formatSize(2.5 * 1024 ** 3)).toBe('2.50 GiB')
    expect(formatSize(1.5 * 1024 ** 4)).toBe('1.50 TiB')
  })

  it('formats swarm counts', () => {
    expect(formatSwarm(10, 4)).toBe('S:10 / P:4')
    expect(formatSwarm(10, null)).toBe('S:10')
    expect(formatSwarm(null, 4)).toBe('P:4')
    expect(formatSwarm(null, null)).toBeNull()
  })

  it('formats poll intervals and default labels', () => {
    expect(formatIntervalSecs(45)).toBe('45s')
    expect(formatIntervalSecs(300)).toBe('5m')
    expect(formatIntervalSecs(7200)).toBe('2h')
    expect(formatDefaultInterval(1800)).toBe('30m (1800s)')
    expect(formatDefaultInterval(45)).toBe('45s')

    expect(
      watchlistIntervalLabel(
        makeWatchlist({
          poll_interval_secs: null,
          effective_poll_interval_secs: 1800,
        }),
      ),
    ).toBe('30m (default)')
    expect(
      watchlistIntervalLabel(
        makeWatchlist({
          poll_interval_secs: 300,
          effective_poll_interval_secs: 300,
        }),
      ),
    ).toBe('5m')
  })

  it('formats relative timestamps including future and invalid values', () => {
    vi.useFakeTimers()
    vi.setSystemTime(new Date('2026-12-29T16:00:00Z'))

    expect(formatRelativeTime('not-a-date')).toBe('')
    expect(formatRelativeTime('2026-12-29T16:05:00Z')).toBe('just now')
    expect(formatRelativeTime('2026-12-29T15:59:30Z')).toBe('30s ago')
    expect(formatRelativeTime('2026-12-29T15:45:00Z')).toBe('15m ago')
    expect(formatRelativeTime('2026-12-29T13:00:00Z')).toBe('3h ago')
    expect(formatRelativeTime('2026-12-26T16:00:00Z')).toBe('3d ago')
  })

  it('maps payload kinds to open labels', () => {
    expect(openLabel('magnet')).toBe('Magnet')
    expect(openLabel('nzb')).toBe('NZB')
    expect(openLabel('torrent')).toBe('Torrent')
    expect(openLabel('link')).toBe('Open')
  })

  it('pluralizes regular and irregular nouns', () => {
    expect(pluralize(0, 'item')).toBe('items')
    expect(pluralize(1, 'item')).toBe('item')
    expect(pluralize(2, 'item')).toBe('items')
    expect(pluralize(0, 'entry', 'entries')).toBe('entries')
    expect(pluralize(1, 'entry', 'entries')).toBe('entry')
    expect(pluralize(42, 'entry', 'entries')).toBe('entries')
  })
})

describe('matchingTargets', () => {
  it('filters by enabled, payload_kinds, and case-insensitive watchlist_tags', () => {
    const entry = makeEntry({
      payload_kind: 'magnet',
      watchlist: { id: 1, title: 'Linux', tag: 'Linux' },
    })

    const targets = [
      makeTarget({
        id: 'qbit-all',
        payload_kinds: ['magnet'],
        watchlist_tags: [],
      }),
      makeTarget({
        id: 'qbit-linux',
        payload_kinds: ['magnet'],
        watchlist_tags: ['linux'],
      }),
      makeTarget({
        id: 'qbit-tv',
        payload_kinds: ['magnet'],
        watchlist_tags: ['tv'],
      }),
      makeTarget({ id: 'sab', payload_kinds: ['nzb'], watchlist_tags: [] }),
      makeTarget({
        id: 'disabled',
        enabled: false,
        payload_kinds: ['magnet'],
        watchlist_tags: [],
      }),
    ]

    expect(matchingTargets(targets, entry).map((t) => t.id)).toEqual([
      'qbit-all',
      'qbit-linux',
    ])
  })

  it('returns no targets when entry has neither download_url nor entry_url', () => {
    const entry = makeEntry({ download_url: null, entry_url: null })
    expect(matchingTargets([makeTarget()], entry)).toEqual([])
  })

  it('excludes tag-scoped targets when entry watchlist has no tag', () => {
    const entry = makeEntry({
      watchlist: { id: 1, title: 'Untagged', tag: null },
    })
    const scoped = makeTarget({ watchlist_tags: ['linux'] })
    expect(matchingTargets([scoped], entry)).toEqual([])
  })
})
