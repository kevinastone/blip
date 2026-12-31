<script lang="ts">
  import { api } from '../api'
  import type { ParsedFeed } from '../types'
  import { parsePollOverride } from '../watchlists'
  import FeedPreview from './FeedPreview.svelte'

  interface Props {
    defaultIntervalSecs: number
    onCreated: () => Promise<void>
  }

  let { defaultIntervalSecs, onCreated }: Props = $props()

  let url = $state('')
  let title = $state('')
  let tag = $state('')
  let interval = $state<string | number | null>('')
  let submitting = $state(false)
  let submitError = $state<string | null>(null)

  let previewLoading = $state(false)
  let previewError = $state<string | null>(null)
  let previewData = $state<ParsedFeed | null>(null)

  async function handleSubmit(ev: SubmitEvent) {
    ev.preventDefault()
    if (submitting) return
    submitError = null

    const parsed = parsePollOverride(interval)
    if (!parsed.ok) {
      submitError = parsed.error
      return
    }

    submitting = true
    try {
      await api.createWatchlist({
        url: url.trim(),
        title: title.trim() || null,
        tag: tag.trim() || null,
        poll_interval_secs: parsed.value,
        enabled: true,
      })
      url = ''
      title = ''
      tag = ''
      interval = ''
      previewData = null
      previewError = null
      await onCreated()
    } catch (err) {
      submitError =
        err instanceof Error ? err.message : 'Failed to create watchlist'
    } finally {
      submitting = false
    }
  }

  async function handlePreview() {
    const trimmed = url.trim()
    if (!trimmed) {
      previewError = 'Enter a feed URL to preview.'
      previewData = null
      return
    }
    previewLoading = true
    previewError = null
    previewData = null
    try {
      const res = await api.previewFeed(trimmed)
      previewData = { ...res, entries: res.entries.slice(0, 8) }
      if (!title.trim() && res.title) {
        title = res.title
      }
    } catch (err) {
      previewError = err instanceof Error ? err.message : 'Failed to preview feed'
    } finally {
      previewLoading = false
    }
  }
</script>

<section class="mt-4 rounded-lg border border-border bg-elevated p-4">
  <h2 class="mt-0 mb-3 text-base font-semibold">Add RSS / Atom Watchlist</h2>
  <form onsubmit={handleSubmit}>
    <div class="grid grid-cols-1 gap-3 md:grid-cols-[2fr_1.2fr_0.8fr_0.9fr]">
      <div class="flex flex-col gap-1">
        <label for="add-feed-url" class="text-xs text-muted">
          Feed URL (RSS / Atom / Torznab / Newznab)
        </label>
        <input
          type="url"
          id="add-feed-url"
          class="input-ctrl"
          bind:value={url}
          required
          placeholder="https://knaben.org/rss/... or https://indexer/api?t=search&apikey=..."
        />
      </div>

      <div class="flex flex-col gap-1">
        <label for="add-title" class="text-xs text-muted">Title (optional)</label>
        <input
          type="text"
          id="add-title"
          class="input-ctrl"
          bind:value={title}
          placeholder="Auto-detected on first poll"
        />
      </div>

      <div class="flex flex-col gap-1">
        <label for="add-tag" class="text-xs text-muted">Tag (optional)</label>
        <input
          type="text"
          id="add-tag"
          class="input-ctrl"
          bind:value={tag}
          placeholder="tv, movies, isos…"
        />
      </div>

      <div class="flex flex-col gap-1">
        <label for="add-interval" class="text-xs text-muted">Poll Override (secs)</label>
        <input
          type="number"
          id="add-interval"
          class="input-ctrl"
          bind:value={interval}
          min="30"
          placeholder="Inherit ({defaultIntervalSecs}s)"
        />
      </div>
    </div>

    <div class="mt-3 flex flex-wrap items-center gap-2">
      <button type="submit" class="btn btn-primary" disabled={submitting}>
        {submitting ? 'Adding…' : '+ Add Watchlist'}
      </button>
      <button type="button" class="btn" disabled={previewLoading} onclick={handlePreview}>
        {previewLoading ? 'Fetching…' : 'Preview Feed'}
      </button>
      {#if submitError}
        <span class="text-xs text-danger" role="alert">{submitError}</span>
      {/if}
    </div>
  </form>

  {#if previewError || previewData}
    <div class="mt-4 border-t border-border pt-3">
      {#if previewError}
        <p class="m-0 text-xs text-danger">{previewError}</p>
      {:else if previewData}
        <FeedPreview preview={previewData} />
      {/if}
    </div>
  {/if}
</section>
