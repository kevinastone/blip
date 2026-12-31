<script lang="ts">
  import { api } from '../api'
  import type { Watchlist } from '../types'
  import { parsePollOverride } from '../watchlists'

  interface Props {
    watchlist: Watchlist
    defaultIntervalSecs: number
    onCancel: () => void
    onSaved: () => Promise<void>
  }

  let { watchlist: wl, defaultIntervalSecs, onCancel, onSaved }: Props =
    $props()

  let title = $state('')
  let tag = $state('')
  let interval = $state<string | number | null>('')
  let url = $state('')
  let submitting = $state(false)
  let errorMsg = $state<string | null>(null)

  $effect(() => {
    title = wl.title
    tag = wl.tag ?? ''
    interval = wl.poll_interval_secs !== null ? String(wl.poll_interval_secs) : ''
    url = ''
    errorMsg = null
  })

  async function handleSubmit(ev: SubmitEvent) {
    ev.preventDefault()
    if (submitting) return
    errorMsg = null

    const parsed = parsePollOverride(interval)
    if (!parsed.ok) {
      errorMsg = parsed.error
      return
    }

    const payload: {
      title: string
      tag: string | null
      poll_interval_secs: number | null
      url?: string
    } = {
      title: title.trim(),
      tag: tag.trim() ? tag.trim() : null,
      poll_interval_secs: parsed.value,
    }
    if (url.trim()) {
      payload.url = url.trim()
    }

    submitting = true
    try {
      await api.updateWatchlist(wl.id, payload)
      onCancel()
      await onSaved()
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : 'Failed to update watchlist'
    } finally {
      submitting = false
    }
  }
</script>

<tr class="border-b border-border bg-bg last:border-b-0">
  <td colspan="6" class="p-4">
    <form onsubmit={handleSubmit}>
      <div class="grid grid-cols-1 gap-3 md:grid-cols-[2fr_1.2fr_0.8fr_0.9fr]">
        <div class="flex flex-col gap-1">
          <label for="edit-title-{wl.id}" class="text-xs text-muted">Title</label>
          <input
            type="text"
            id="edit-title-{wl.id}"
            class="input-ctrl"
            bind:value={title}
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
            bind:value={tag}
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
            bind:value={interval}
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
            bind:value={url}
            placeholder="Leave blank to keep current URL"
          />
        </div>
      </div>

      <div class="mt-3 flex flex-wrap items-center gap-2">
        <button type="submit" class="btn btn-sm btn-primary" disabled={submitting}>
          {submitting ? 'Saving…' : 'Save Changes'}
        </button>
        <button type="button" class="btn btn-sm" onclick={onCancel}>
          Cancel
        </button>
        {#if errorMsg}
          <span class="text-xs text-danger" role="alert">{errorMsg}</span>
        {/if}
      </div>
    </form>
  </td>
</tr>
