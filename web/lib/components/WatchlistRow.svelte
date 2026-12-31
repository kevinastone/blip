<script lang="ts">
  import { onDestroy } from 'svelte'
  import { api } from '../api'
  import { clock } from '../clock.svelte'
  import { formatRelativeTime, watchlistIntervalLabel } from '../format'
  import { routes } from '../routes'
  import type { Watchlist } from '../types'
  import { parsePollOverride } from '../watchlists'

  interface Props {
    watchlist: Watchlist
    strictMode: boolean
    defaultIntervalSecs: number
    editing: boolean
    onToggleEdit: () => void
    onChanged: () => Promise<void>
    onError: (message: string | null) => void
  }

  let {
    watchlist: wl,
    strictMode,
    defaultIntervalSecs,
    editing,
    onToggleEdit,
    onChanged,
    onError,
  }: Props = $props()

  let editTitle = $state('')
  let editTag = $state('')
  let editInterval = $state<string | number | null>('')
  let editUrl = $state('')
  let editSubmitting = $state(false)
  let editError = $state<string | null>(null)
  let pollState = $state<'idle' | 'pending' | 'queued' | 'error'>('idle')
  let pollTimer: ReturnType<typeof setTimeout> | null = null

  onDestroy(() => {
    if (pollTimer !== null) clearTimeout(pollTimer)
  })

  $effect(() => {
    if (editing) {
      editTitle = wl.title
      editTag = wl.tag ?? ''
      editInterval =
        wl.poll_interval_secs !== null ? String(wl.poll_interval_secs) : ''
      editUrl = ''
      editError = null
    }
  })

  async function handlePoll() {
    if (pollTimer !== null) clearTimeout(pollTimer)
    pollState = 'pending'
    try {
      await api.refreshWatchlist(wl.id)
      pollState = 'queued'
      pollTimer = setTimeout(() => {
        pollState = 'idle'
        pollTimer = null
      }, 2000)
    } catch {
      pollState = 'error'
      pollTimer = setTimeout(() => {
        pollState = 'idle'
        pollTimer = null
      }, 2500)
    }
  }

  async function handleToggleEnabled() {
    onError(null)
    try {
      await api.updateWatchlist(wl.id, { enabled: !wl.enabled })
      await onChanged()
    } catch (err) {
      onError(err instanceof Error ? err.message : 'Failed to toggle watchlist')
    }
  }

  async function handleDelete() {
    if (!window.confirm(`Delete watchlist "${wl.title}" and all its entries?`)) {
      return
    }
    onError(null)
    try {
      await api.deleteWatchlist(wl.id)
      if (editing) onToggleEdit()
      await onChanged()
    } catch (err) {
      onError(err instanceof Error ? err.message : 'Failed to delete watchlist')
    }
  }

  async function handleEditSubmit(ev: SubmitEvent) {
    ev.preventDefault()
    if (editSubmitting) return
    editError = null

    const parsed = parsePollOverride(editInterval)
    if (!parsed.ok) {
      editError = parsed.error
      return
    }

    const payload: {
      title: string
      tag: string | null
      poll_interval_secs: number | null
      url?: string
    } = {
      title: editTitle.trim(),
      tag: editTag.trim() ? editTag.trim() : null,
      poll_interval_secs: parsed.value,
    }
    if (editUrl.trim()) {
      payload.url = editUrl.trim()
    }

    editSubmitting = true
    try {
      await api.updateWatchlist(wl.id, payload)
      onToggleEdit()
      await onChanged()
    } catch (err) {
      editError = err instanceof Error ? err.message : 'Failed to update watchlist'
    } finally {
      editSubmitting = false
    }
  }

  const pollLabels: Record<typeof pollState, string> = {
    idle: 'Poll',
    pending: '…',
    queued: 'Queued ✓',
    error: 'Err',
  }
</script>

<tr class="border-b border-border last:border-b-0">
  <td class="px-3 py-2 align-middle">
    <div class="flex flex-wrap items-center gap-1.5">
      <a
        href={routes.entries({ scope: { kind: 'watchlist', id: wl.id }, view: 'unread' })}
        class="font-semibold text-ink hover:text-accent hover:underline"
      >
        {wl.title}
      </a>
      {#if wl.managed_by_config}
        <span
          class="badge bg-warn/14 text-warn"
          title="Managed declaratively via config file"
        >
          CONFIG
        </span>
      {/if}
      {#if !wl.enabled}
        <span class="badge border-border bg-hover text-muted">PAUSED</span>
      {/if}
      {#if wl.tag}
        <a
          href={routes.entries({ scope: { kind: 'tag', tag: wl.tag }, view: 'unread' })}
          class="badge bg-accent/12 text-accent hover:bg-accent/20"
        >
          #{wl.tag}
        </a>
      {/if}
    </div>
  </td>

  <td
    class="max-w-85 truncate px-3 py-2 align-middle font-mono text-xs text-muted"
    title={wl.url}
  >
    {wl.url}
  </td>

  <td class="px-3 py-2 align-middle font-mono text-xs">
    {watchlistIntervalLabel(wl)}
  </td>

  <td class="px-3 py-2 align-middle">
    <div>
      {wl.poll.last_polled_at
        ? formatRelativeTime(wl.poll.last_polled_at, clock.now)
        : 'never'}
    </div>
    {#if wl.poll.last_error}
      <div class="text-xs text-danger" title={wl.poll.last_error}>
        ⚠ {wl.poll.last_error}
      </div>
    {:else if wl.poll.last_polled_at}
      <div class="text-xs text-success">Healthy</div>
    {/if}
  </td>

  <td class="px-3 py-2 align-middle font-mono text-xs">
    <a
      href={routes.entries({ scope: { kind: 'watchlist', id: wl.id }, view: 'unread' })}
      class="hover:text-accent hover:underline"
    >
      {wl.counts.unread}
    </a>
    <span class="text-dim">/ {wl.counts.total}</span>
  </td>

  <td class="px-3 py-2 align-middle">
    <div class="flex flex-wrap items-center gap-1.5">
      <button
        type="button"
        class="btn btn-sm {pollState === 'queued'
          ? 'btn-ok'
          : pollState === 'error'
            ? 'btn-err'
            : ''}"
        disabled={pollState === 'pending'}
        onclick={handlePoll}
      >
        {pollLabels[pollState]}
      </button>

      {#if !strictMode}
        <button
          type="button"
          class="btn btn-sm"
          disabled={wl.managed_by_config}
          title={wl.managed_by_config ? 'Edit in declarative config file' : 'Edit watchlist'}
          onclick={onToggleEdit}
        >
          Edit
        </button>

        <button type="button" class="btn btn-sm" onclick={handleToggleEnabled}>
          {wl.enabled ? 'Pause' : 'Resume'}
        </button>

        <button
          type="button"
          class="btn btn-sm btn-danger"
          disabled={wl.managed_by_config}
          title={wl.managed_by_config
            ? 'Remove from declarative config file to delete'
            : 'Delete watchlist'}
          onclick={handleDelete}
        >
          Delete
        </button>
      {/if}
    </div>
  </td>
</tr>

{#if !strictMode && !wl.managed_by_config && editing}
  <tr class="border-b border-border bg-bg last:border-b-0">
    <td colspan="6" class="p-4">
      <form onsubmit={handleEditSubmit}>
        <div class="grid grid-cols-1 gap-3 md:grid-cols-[2fr_1.2fr_0.8fr_0.9fr]">
          <div class="flex flex-col gap-1">
            <label for="edit-title-{wl.id}" class="text-xs text-muted">Title</label>
            <input
              type="text"
              id="edit-title-{wl.id}"
              class="input-ctrl"
              bind:value={editTitle}
              required
            />
          </div>

          <div class="flex flex-col gap-1">
            <label for="edit-tag-{wl.id}" class="text-xs text-muted">
              Tag (optional)
            </label>
            <input
              type="text"
              id="edit-tag-{wl.id}"
              class="input-ctrl"
              bind:value={editTag}
              placeholder="tv, movies, isos…"
            />
          </div>

          <div class="flex flex-col gap-1">
            <label for="edit-interval-{wl.id}" class="text-xs text-muted">
              Poll Override (secs)
            </label>
            <input
              type="number"
              id="edit-interval-{wl.id}"
              class="input-ctrl"
              bind:value={editInterval}
              min="30"
              placeholder="Inherit ({defaultIntervalSecs}s)"
            />
          </div>

          <div class="flex flex-col gap-1">
            <label for="edit-url-{wl.id}" class="text-xs text-muted">
              Replace Feed URL (optional)
            </label>
            <input
              type="url"
              id="edit-url-{wl.id}"
              class="input-ctrl"
              bind:value={editUrl}
              placeholder="Leave blank to keep current URL"
            />
          </div>
        </div>

        <div class="mt-3 flex flex-wrap items-center gap-2">
          <button type="submit" class="btn btn-sm btn-primary" disabled={editSubmitting}>
            {editSubmitting ? 'Saving…' : 'Save Changes'}
          </button>
          <button type="button" class="btn btn-sm" onclick={onToggleEdit}>
            Cancel
          </button>
          {#if editError}
            <span class="text-xs text-danger">{editError}</span>
          {/if}
        </div>
      </form>
    </td>
  </tr>
{/if}
