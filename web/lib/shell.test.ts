import { afterEach, describe, expect, it, vi } from 'vitest'
import { api } from './api'
import { ShellState } from './shell.svelte'
import { makeStatus, makeWatchlist } from './test-fixtures'

class FakeEventSource {
  static instances: FakeEventSource[] = []
  url: string
  closed = false
  private listeners = new Map<string, Set<EventListener>>()

  constructor(url: string) {
    this.url = url
    FakeEventSource.instances.push(this)
  }

  addEventListener(type: string, listener: EventListener) {
    let set = this.listeners.get(type)
    if (!set) {
      set = new Set()
      this.listeners.set(type, set)
    }
    set.add(listener)
  }

  removeEventListener(type: string, listener: EventListener) {
    this.listeners.get(type)?.delete(listener)
  }

  emit(type: string) {
    for (const fn of this.listeners.get(type) ?? []) {
      fn(new Event(type))
    }
  }

  close() {
    this.closed = true
  }
}

describe('ShellState SSE subscription', () => {
  afterEach(() => {
    FakeEventSource.instances = []
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      value: 'visible',
    })
  })

  it('invalidates entries/entry deps and refreshes status and watchlists when a polled event arrives', async () => {
    vi.stubGlobal('EventSource', FakeEventSource)
    const status = makeStatus({ counts: { unread: 7, starred: 1, total: 12 } })
    const watchlists = [makeWatchlist({ title: 'Updated Feed' })]
    const statusSpy = vi.spyOn(api, 'getStatus').mockResolvedValue(status)
    const wlSpy = vi.spyOn(api, 'listWatchlists').mockResolvedValue(watchlists)
    const invalidateSpy = vi.fn().mockResolvedValue(undefined)

    const state = new ShellState(invalidateSpy)
    const stop = state.subscribeToEvents()

    expect(FakeEventSource.instances).toHaveLength(1)
    expect(FakeEventSource.instances[0].url).toBe('/api/v1/events')

    FakeEventSource.instances[0].emit('polled')
    await vi.waitFor(() => {
      expect(statusSpy).toHaveBeenCalledTimes(1)
      expect(wlSpy).toHaveBeenCalledTimes(1)
      expect(state.counts.unread).toBe(7)
      expect(state.watchlists[0]?.title).toBe('Updated Feed')
    })

    expect(invalidateSpy).toHaveBeenCalledWith('blip:entries')
    expect(invalidateSpy).toHaveBeenCalledWith('blip:entry')

    stop()
    expect(FakeEventSource.instances[0].closed).toBe(true)
  })

  it('defers refresh while tab is hidden and flushes when visible again', async () => {
    vi.stubGlobal('EventSource', FakeEventSource)
    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      value: 'hidden',
    })

    const statusSpy = vi.spyOn(api, 'getStatus').mockResolvedValue(makeStatus())
    const wlSpy = vi
      .spyOn(api, 'listWatchlists')
      .mockResolvedValue([makeWatchlist()])
    const invalidateSpy = vi.fn().mockResolvedValue(undefined)

    const state = new ShellState(invalidateSpy)
    const stop = state.subscribeToEvents()

    FakeEventSource.instances[0].emit('polled')
    expect(statusSpy).not.toHaveBeenCalled()
    expect(wlSpy).not.toHaveBeenCalled()
    expect(invalidateSpy).not.toHaveBeenCalled()

    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      value: 'visible',
    })
    document.dispatchEvent(new Event('visibilitychange'))

    await vi.waitFor(() => {
      expect(statusSpy).toHaveBeenCalledTimes(1)
      expect(wlSpy).toHaveBeenCalledTimes(1)
    })
    expect(invalidateSpy).toHaveBeenCalledWith('blip:entries')
    expect(invalidateSpy).toHaveBeenCalledWith('blip:entry')

    stop()
  })

  it('captures startup load errors and clears them on retry', async () => {
    vi.spyOn(api, 'getStatus').mockRejectedValueOnce(new Error('Network down'))
    vi.spyOn(api, 'listWatchlists').mockResolvedValue([])
    vi.spyOn(api, 'listTargets').mockResolvedValue([])

    const state = new ShellState()
    await state.load()
    expect(state.loadError).toBe('Network down')
    expect(state.loading).toBe(false)

    vi.spyOn(api, 'getStatus').mockResolvedValueOnce(makeStatus())
    await state.load()
    expect(state.loadError).toBeNull()
    expect(state.status).not.toBeNull()
  })

  it('tracks last visited entries href', () => {
    const state = new ShellState()
    expect(state.lastEntriesHref).toBeNull()
    state.recordEntriesHref('/watchlists/2/starred?q=4k')
    expect(state.lastEntriesHref).toBe('/watchlists/2/starred?q=4k')
  })
})
