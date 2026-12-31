import { api } from './api'
import type { DispatchStatus } from './components/DispatchButtons.svelte'
import type { DispatchMutationResponse } from './types'

const OK_CLEAR_MS = 2500
const ERROR_CLEAR_MS = 3000

export class DispatchController {
  byEntry = $state<Record<number, Record<string, DispatchStatus>>>({})
  private timers = new Map<string, ReturnType<typeof setTimeout>>()

  forEntry(entryId: number): Record<string, DispatchStatus> {
    return this.byEntry[entryId] ?? {}
  }

  private setStatus(
    entryId: number,
    targetId: string,
    status: DispatchStatus | null,
  ): void {
    const key = `${entryId}:${targetId}`
    const prev = this.timers.get(key)
    if (prev !== undefined) {
      clearTimeout(prev)
      this.timers.delete(key)
    }

    const existing = { ...(this.byEntry[entryId] ?? {}) }
    if (status === null) {
      delete existing[targetId]
    } else {
      existing[targetId] = status
    }
    this.byEntry = { ...this.byEntry, [entryId]: existing }
  }

  private scheduleClear(
    entryId: number,
    targetId: string,
    delayMs: number,
  ): void {
    const key = `${entryId}:${targetId}`
    const timer = setTimeout(() => {
      this.timers.delete(key)
      this.setStatus(entryId, targetId, null)
    }, delayMs)
    this.timers.set(key, timer)
  }

  async dispatch(
    entryId: number,
    targetId: string,
  ): Promise<DispatchMutationResponse | null> {
    this.setStatus(entryId, targetId, { state: 'pending' })
    try {
      const res = await api.dispatchEntry(entryId, targetId)
      this.setStatus(entryId, targetId, {
        state: 'ok',
        message: res.receipt.message,
      })
      this.scheduleClear(entryId, targetId, OK_CLEAR_MS)
      return res
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Dispatch failed'
      this.setStatus(entryId, targetId, { state: 'error', message: msg })
      this.scheduleClear(entryId, targetId, ERROR_CLEAR_MS)
      return null
    }
  }

  destroy(): void {
    for (const timer of this.timers.values()) clearTimeout(timer)
    this.timers.clear()
  }
}
