import { describe, expect, it, vi } from 'vitest'
import { entryShortcuts, handleShortcut } from './keyboard'
import { makeEntry, makeTarget } from './test-fixtures'

describe('keyboard shortcut helpers', () => {
  it('dispatches bound keys, calls preventDefault, and skips when action returns false', () => {
    const run = vi.fn()
    const skipped = vi.fn(() => false)

    const ev1 = new KeyboardEvent('keydown', { key: 'm', cancelable: true })
    expect(handleShortcut(ev1, { m: run, x: skipped })).toBe(true)
    expect(run).toHaveBeenCalledTimes(1)
    expect(ev1.defaultPrevented).toBe(true)

    const ev2 = new KeyboardEvent('keydown', { key: 'x', cancelable: true })
    expect(handleShortcut(ev2, { m: run, x: skipped })).toBe(false)
    expect(skipped).toHaveBeenCalledTimes(1)
    expect(ev2.defaultPrevented).toBe(false)

    const ev3 = new KeyboardEvent('keydown', {
      key: 'm',
      ctrlKey: true,
      cancelable: true,
    })
    expect(handleShortcut(ev3, { m: run })).toBe(false)
    expect(run).toHaveBeenCalledTimes(1)
  })

  it('builds shared entry shortcuts and skips pending dispatch targets', () => {
    const entry = makeEntry({ download_url: null, entry_url: null })
    const target = makeTarget({ id: 'qbit' })
    const onToggleRead = vi.fn()
    const onToggleStar = vi.fn()
    const onDispatch = vi.fn()

    const bindings = entryShortcuts({
      entry,
      targets: [target],
      dispatchStates: { qbit: { state: 'pending' } },
      onToggleRead,
      onToggleStar,
      onDispatch,
    })

    expect(
      handleShortcut(new KeyboardEvent('keydown', { key: 'm' }), bindings),
    ).toBe(true)
    expect(onToggleRead).toHaveBeenCalledTimes(1)

    expect(
      handleShortcut(new KeyboardEvent('keydown', { key: 's' }), bindings),
    ).toBe(true)
    expect(onToggleStar).toHaveBeenCalledTimes(1)

    expect(
      handleShortcut(new KeyboardEvent('keydown', { key: 'c' }), bindings),
    ).toBe(false)
    expect(
      handleShortcut(new KeyboardEvent('keydown', { key: 'v' }), bindings),
    ).toBe(false)
    expect(
      handleShortcut(new KeyboardEvent('keydown', { key: 'd' }), bindings),
    ).toBe(false)
    expect(onDispatch).not.toHaveBeenCalled()
  })
})
