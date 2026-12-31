import { afterEach, describe, expect, it, vi } from 'vitest'
import { Clock } from './clock.svelte'

describe('Clock', () => {
  afterEach(() => {
    vi.useRealTimers()
    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      value: 'visible',
    })
  })

  it('ticks on interval while visible, pauses while hidden, and catches up on visibilitychange', () => {
    vi.useFakeTimers()
    vi.setSystemTime(new Date('2026-12-31T18:00:00Z'))

    const c = new Clock()
    const stop = c.start(60_000)
    expect(c.now).toBe(Date.parse('2026-12-31T18:00:00Z'))

    vi.advanceTimersByTime(60_000)
    expect(c.now).toBe(Date.parse('2026-12-31T18:01:00Z'))

    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      value: 'hidden',
    })
    vi.advanceTimersByTime(120_000)
    expect(c.now).toBe(Date.parse('2026-12-31T18:01:00Z'))

    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      value: 'visible',
    })
    document.dispatchEvent(new Event('visibilitychange'))
    expect(c.now).toBe(Date.parse('2026-12-31T18:03:00Z'))

    stop()
    vi.advanceTimersByTime(60_000)
    expect(c.now).toBe(Date.parse('2026-12-31T18:03:00Z'))
  })
})
