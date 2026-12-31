import { fireEvent, render, screen } from '@testing-library/svelte'
import { afterEach, describe, expect, it, vi } from 'vitest'
import AsyncActionButton from './AsyncActionButton.svelte'

describe('AsyncActionButton', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  it('transitions idle -> pending -> ok -> idle and invokes onSuccess', async () => {
    vi.useFakeTimers()
    let resolveAction!: () => void
    const action = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveAction = resolve
        }),
    )
    const onSuccess = vi.fn()

    render(AsyncActionButton, {
      props: {
        action,
        idleLabel: 'Poll',
        pendingLabel: 'Polling…',
        okLabel: 'Queued ✓',
        onSuccess,
      },
    })

    const btn = screen.getByRole('button', { name: 'Poll' })
    await fireEvent.click(btn)

    expect(btn).toHaveTextContent('Polling…')
    expect(btn).toBeDisabled()

    resolveAction()
    await vi.waitFor(() => {
      expect(btn).toHaveTextContent('Queued ✓')
    })
    expect(onSuccess).toHaveBeenCalledTimes(1)
    expect(btn).toBeEnabled()

    vi.advanceTimersByTime(2000)
    await vi.waitFor(() => {
      expect(btn).toHaveTextContent('Poll')
    })
  })

  it('shows error label on rejection and resets after delay', async () => {
    vi.useFakeTimers()
    const action = vi.fn().mockRejectedValue(new Error('boom'))

    render(AsyncActionButton, {
      props: {
        action,
        idleLabel: 'Poll',
        errorLabel: 'Err',
      },
    })

    const btn = screen.getByRole('button', { name: 'Poll' })
    await fireEvent.click(btn)

    await vi.waitFor(() => {
      expect(btn).toHaveTextContent('Err')
    })

    vi.advanceTimersByTime(2500)
    await vi.waitFor(() => {
      expect(btn).toHaveTextContent('Poll')
    })
  })
})
