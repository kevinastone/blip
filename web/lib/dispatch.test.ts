import { afterEach, describe, expect, it, vi } from 'vitest'
import { api } from './api'
import { DispatchController } from './dispatch.svelte'
import { makeEntry } from './test-fixtures'

describe('DispatchController', () => {
  afterEach(() => {
    vi.restoreAllMocks()
    vi.useRealTimers()
  })

  it('tracks pending -> ok -> auto-cleared lifecycle', async () => {
    vi.useFakeTimers()
    const entry = makeEntry({ id: 10 })
    const response = {
      receipt: {
        target_id: 'qbit',
        target_name: 'qBittorrent',
        message: 'Added to queue',
        auto_marked_read: true,
      },
      entry: { ...entry, is_read: true },
      counts: { unread: 0, starred: 0, total: 1 },
    }
    vi.spyOn(api, 'dispatchEntry').mockResolvedValue(response)

    const ctrl = new DispatchController()
    const promise = ctrl.dispatch(10, 'qbit')
    expect(ctrl.forEntry(10).qbit).toEqual({ state: 'pending' })

    const res = await promise
    expect(res).toEqual(response)
    expect(ctrl.forEntry(10).qbit).toEqual({
      state: 'ok',
      message: 'Added to queue',
    })

    vi.advanceTimersByTime(2500)
    expect(ctrl.forEntry(10).qbit).toBeUndefined()
    ctrl.destroy()
  })

  it('tracks error state, returns null, and cancels pending timers on destroy', async () => {
    vi.useFakeTimers()
    vi.spyOn(api, 'dispatchEntry').mockRejectedValue(
      new Error('Connection refused'),
    )

    const ctrl = new DispatchController()
    const res = await ctrl.dispatch(12, 'sab')
    expect(res).toBeNull()
    expect(ctrl.forEntry(12).sab).toEqual({
      state: 'error',
      message: 'Connection refused',
    })

    ctrl.destroy()
    vi.advanceTimersByTime(5000)
    // Timer was cleared on destroy so state was not mutated after teardown
    expect(ctrl.forEntry(12).sab).toEqual({
      state: 'error',
      message: 'Connection refused',
    })
  })
})
