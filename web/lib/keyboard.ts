import type { DispatchStatus } from './components/DispatchButtons.svelte'
import { copyToClipboard, matchingTargets } from './format'
import type { Entry, TargetSummary } from './types'

export type KeyAction = (() => void) | (() => boolean | undefined)
export type KeyBindings = Record<string, KeyAction>

export function isTypingTarget(ev: KeyboardEvent): boolean {
  if (ev.metaKey || ev.ctrlKey || ev.altKey) return true
  const el = ev.target as HTMLElement | null
  if (!el) return false
  if (el.isContentEditable) return true
  const tag = el.tagName
  return tag === 'INPUT' || tag === 'SELECT' || tag === 'TEXTAREA'
}

export function handleShortcut(
  ev: KeyboardEvent,
  bindings: KeyBindings,
): boolean {
  if (isTypingTarget(ev)) return false
  const action = bindings[ev.key]
  if (!action) return false
  if (action() === false) return false
  ev.preventDefault()
  return true
}

export function entryShortcuts(opts: {
  entry: Entry
  targets: TargetSummary[]
  dispatchStates?: Record<string, DispatchStatus>
  onToggleRead: () => void
  onToggleStar: () => void
  onDispatch: (targetId: string) => void
}): KeyBindings {
  const {
    entry,
    targets,
    dispatchStates,
    onToggleRead,
    onToggleStar,
    onDispatch,
  } = opts

  return {
    m: () => onToggleRead(),
    s: () => onToggleStar(),
    c: () => {
      if (!entry.download_url) return false
      void copyToClipboard(entry.download_url)
    },
    d: () => {
      const first = matchingTargets(targets, entry)[0]
      if (!first || dispatchStates?.[first.id]?.state === 'pending') {
        return false
      }
      onDispatch(first.id)
    },
    v: () => {
      if (!entry.entry_url) return false
      window.open(entry.entry_url, '_blank', 'noopener')
    },
  }
}
