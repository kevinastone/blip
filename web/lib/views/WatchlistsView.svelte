<script lang="ts">
  import { api } from '../api'
  import { buildEntriesHref } from '../entries-query'
  import {
    copyToClipboard,
    formatDefaultInterval,
    formatRelativeTime,
    formatSize,
    formatSwarm,
    payloadBadgeClasses,
    watchlistIntervalLabel,
  } from '../format'
  import type { ParsedFeed, StatusResponse, Watchlist } from '../types'

  interface Props {
    status: StatusResponse | null
    watchlists: Watchlist[]
    onChanged: () => Promise<void>
  }

  let { status, watchlists, onChanged }: Props = $props()

  let strictMode = $derived(status?.reconcile_mode === 'strict')
  let defaultIntervalSecs = $derived(status?.polling.default_interval_secs ?? 1800)

  // Add watchlist form state
  let addUrl = $state('')
  let addTitle = $state('')
  let addTag = $state('')
  let addInterval = $state<string | number | null>('')
  let addSubmitting = $state(false)
  let bannerError = $state<string | null>(null)

  // Feed preview state
  let previewLoading = $state(false)
  let previewError = $state<string | null>(null)
  let previewData = $state<ParsedFeed | null>(null)
  let copiedPreviewIdx = $state<number | null>(null)

  // Row edit / poll states
  let editingId = $state<number | null>(null)
  let editTitle = $state('')
  let editTag = $state('')
  let editInterval = $state<string | number | null>('')
  let editUrl = $state('')
  let editSubmitting = $state(false)
  let editError = $state<string | null>(null)
  let pollState = $state<Record<number, 'pending' | 'queued' | 'error'>>({})

  function parsePollOverride(
    raw: string | number | null,
  ): { ok: true; value: number | null } | { ok: false; error: string } {
    if (raw === null) return { ok: true, value: null }
    const text = String(raw).trim()
    if (text === '') return { ok: true, value: null }
    const n = Number(text)
    if (!Number.isInteger(n) || n < 30) {
      return { ok: false, error: 'Poll override must be an integer >= 30 seconds' }
    }
    return { ok: true, value: n }
  }

  async function handleAddSubmit(ev: SubmitEvent) {
    ev.preventDefault()
    if (addSubmitting) return
    bannerError = null

    const parsed = parsePollOverride(addInterval)
    if (!parsed.ok) {
      bannerError = parsed.error
      return
    }
    const parsedInterval = parsed.value

    addSubmitting = true
    try {
      await api.createWatchlist({
        url: addUrl.trim(),
        title: addTitle.trim() || null,
        tag: addTag.trim() || null,
        poll_interval_secs: parsedInterval,
        enabled: true,
      })
      addUrl = ''
      addTitle = ''
      addTag = ''
      addInterval = ''
      previewData = null
      previewError = null
      await onChanged()
    } catch (err) {
      bannerError = err instanceof Error ? err.message : 'Failed to create watchlist'
    } finally {
      addSubmitting = false
    }
  }

  async function handlePreview() {
    const trimmed = addUrl.trim()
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
      if (!addTitle.trim() && res.title) {
        addTitle = res.title
      }
    } catch (err) {
      previewError = err instanceof Error ? err.message : 'Failed to preview feed'
    } finally {
      previewLoading = false
    }
  }

  function startEdit(wl: Watchlist) {
    if (editingId === wl.id) {
      editingId = null
      editError = null
      return
    }
    editingId = wl.id
    editTitle = wl.title
    editTag = wl.tag ?? ''
    editInterval = wl.poll_interval_secs !== null ? String(wl.poll_interval_secs) : ''
    editUrl = ''
    editError = null
  }

  async function handleEditSubmit(ev: SubmitEvent, id: number) {
    ev.preventDefault()
    if (editSubmitting) return
    editError = null

    const parsed = parsePollOverride(editInterval)
    if (!parsed.ok) {
      editError = parsed.error
      return
    }
    const pollOverride = parsed.value

    const payload: {
      title: string
      tag: string | null
      poll_interval_secs: number | null
      url?: string
    } = {
      title: editTitle.trim(),
      tag: editTag.trim() ? editTag.trim() : null,
      poll_interval_secs: pollOverride,
    }
    if (editUrl.trim()) {
      payload.url = editUrl.trim()
    }

    editSubmitting = true
    try {
      await api.updateWatchlist(id, payload)
      editingId = null
      await onChanged()
    } catch (err) {
      editError = err instanceof Error ? err.message : 'Failed to update watchlist'
    } finally {
      editSubmitting = false
    }
  }

  async function handleToggleEnabled(wl: Watchlist) {
    bannerError = null
    try {
      await api.updateWatchlist(wl.id, { enabled: !wl.enabled })
      await onChanged()
    } catch (err) {
      bannerError = err instanceof Error ? err.message : 'Failed to toggle watchlist'
    }
  }

  async function handleDelete(wl: Watchlist) {
    if (!window.confirm(`Delete watchlist "${wl.title}" and all its entries?`)) return
    bannerError = null
    try {
      await api.deleteWatchlist(wl.id)
      if (editingId === wl.id) editingId = null
      await onChanged()
    } catch (err) {
      bannerError = err instanceof Error ? err.message : 'Failed to delete watchlist'
    }
  }

  async function handlePollSingle(id: number) {
    pollState = { ...pollState, [id]: 'pending' }
    try {
      await api.refreshWatchlist(id)
      pollState = { ...pollState, [id]: 'queued' }
      setTimeout(() => {
        const next = { ...pollState }
        delete next[id]
        pollState = next
      }, 2000)
    } catch {
      pollState = { ...pollState, [id]: 'error' }
      setTimeout(() => {
        const next = { ...pollState }
        delete next[id]
        pollState = next
      }, 2500)
    }
  }

  async function handleCopyPreview(idx: number, url: string) {
    await copyToClipboard(url)
    copiedPreviewIdx = idx
    setTimeout(() => {
      if (copiedPreviewIdx === idx) copiedPreviewIdx = null
    }, 1500)
  }
</script>

<svelte:head>
  <title>Watchlists — blip</title>
</svelte:head>

{#if status}
  <div
    class="mt-3.5 flex flex-wrap items-center justify-between gap-2.5 rounded-lg border border-border bg-elevated px-3 py-2.5 text-[13px] text-muted"
  >
    <div class="flex flex-wrap items-center gap-x-2 gap-y-1">
      <span>
        <strong class="text-ink">Reconcile Mode:</strong>
        <span class="font-mono text-[11.5px]">{status.reconcile_mode}</span>
      </span>
      <span>·</span>
      <span>
        <strong class="text-ink">Default Poll Interval:</strong>
        <span class="font-mono text-[11.5px]">
          {formatDefaultInterval(status.polling.default_interval_secs)}
        </span>
      </span>
      {#if status.retention.enabled}
        <span>·</span>
        <span>
          <strong class="text-ink">Retention Window:</strong>
          <span class="font-mono text-[11.5px]">
            {status.retention.max_entries_per_watchlist}/feed
          </span>
        </span>
      {/if}
      <span>·</span>
      <span>
        <strong class="text-ink">Backend:</strong>
        <span class="font-mono text-[11.5px]">{status.database_backend}</span>
      </span>
    </div>

    {#if strictMode}
      <span class="badge bg-warn/14 text-warn">GitOps Strict (Read-Only Watchlists)</span>
    {/if}
  </div>
{/if}

{#if bannerError}
  <div class="mt-3.5 rounded-lg border border-danger bg-elevated px-3 py-2.5 text-[13px] text-danger">
    {bannerError}
  </div>
{/if}

{#if !strictMode}
  <section class="mt-3.5 rounded-lg border border-border bg-elevated px-4 py-3.5">
    <h2 class="mt-0 mb-2.5 text-[15px] font-semibold">Add RSS / Atom Watchlist</h2>
    <form onsubmit={handleAddSubmit}>
      <div class="grid grid-cols-1 gap-2.5 md:grid-cols-[2fr_1.2fr_0.8fr_0.9fr]">
        <div class="flex flex-col gap-1">
          <label for="add-feed-url" class="text-[12px] text-muted">
            Feed URL (RSS / Atom / Torznab / Newznab)
          </label>
          <input
            type="url"
            id="add-feed-url"
            class="input-ctrl"
            bind:value={addUrl}
            required
            placeholder="https://knaben.org/rss/... or https://indexer/api?t=search&apikey=..."
          />
        </div>

        <div class="flex flex-col gap-1">
          <label for="add-title" class="text-[12px] text-muted">Title (optional)</label>
          <input
            type="text"
            id="add-title"
            class="input-ctrl"
            bind:value={addTitle}
            placeholder="Auto-detected on first poll"
          />
        </div>

        <div class="flex flex-col gap-1">
          <label for="add-tag" class="text-[12px] text-muted">Tag (optional)</label>
          <input
            type="text"
            id="add-tag"
            class="input-ctrl"
            bind:value={addTag}
            placeholder="tv, movies, isos…"
          />
        </div>

        <div class="flex flex-col gap-1">
          <label for="add-interval" class="text-[12px] text-muted">Poll Override (secs)</label>
          <input
            type="number"
            id="add-interval"
            class="input-ctrl"
            bind:value={addInterval}
            min="30"
            placeholder="Inherit ({defaultIntervalSecs}s)"
          />
        </div>
      </div>

      <div class="mt-2.5 flex flex-wrap items-center gap-2">
        <button type="submit" class="btn btn-primary" disabled={addSubmitting}>
          {addSubmitting ? 'Adding…' : '+ Add Watchlist'}
        </button>
        <button type="button" class="btn" disabled={previewLoading} onclick={handlePreview}>
          {previewLoading ? 'Fetching…' : 'Preview Feed'}
        </button>
      </div>
    </form>

    {#if previewError || previewData}
      <div class="mt-3 border-t border-border pt-2.5">
        {#if previewError}
          <p class="m-0 text-[12px] text-danger">{previewError}</p>
        {:else if previewData}
          <div class="mb-2 text-[13px] text-muted">
            Parsed “{previewData.title ?? 'Untitled Feed'}” — showing {previewData.entries.length}
            sample entries:
          </div>
          <div class="overflow-hidden rounded-lg border border-border bg-bg">
            {#each previewData.entries as item, idx (item.guid)}
              <div
                class="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-2.5 border-b border-border px-3 py-2 last:border-b-0"
              >
                <div class="flex min-w-0 flex-col gap-1">
                  <div class="wrap-break-word text-[13.5px] font-medium text-ink">{item.title}</div>
                  <div class="flex flex-wrap items-center gap-1.75 text-[12px] text-muted">
                    <span class="badge {payloadBadgeClasses(item.payload_kind)}">
                      {item.payload_kind.toUpperCase()}
                    </span>
                    {#if formatSize(item.size_bytes)}
                      <span class="font-mono text-[11.5px]">{formatSize(item.size_bytes)}</span>
                    {/if}
                    {#if formatSwarm(item.seeders, item.peers)}
                      <span class="font-mono text-[11.5px] text-success">
                        {formatSwarm(item.seeders, item.peers)}
                      </span>
                    {/if}
                  </div>
                </div>
                {#if item.download_url}
                  <button
                    type="button"
                    class="btn btn-sm {copiedPreviewIdx === idx ? 'btn-ok' : ''}"
                    onclick={() => {
                      if (item.download_url) handleCopyPreview(idx, item.download_url)
                    }}
                  >
                    {copiedPreviewIdx === idx ? 'Copied ✓' : 'Copy Link'}
                  </button>
                {/if}
              </div>
            {/each}
          </div>
        {/if}
      </div>
    {/if}
  </section>
{/if}

<section class="mt-3.5 rounded-lg border border-border bg-elevated px-4 py-3.5">
  <h2 class="mt-0 mb-2.5 text-[15px] font-semibold">
    Configured Watchlists ({watchlists.length})
  </h2>

  {#if watchlists.length === 0}
    <div class="px-3 py-6 text-center text-muted">
      No watchlists configured yet. Declare <code class="font-mono">watchlists:</code> in
      <code class="font-mono">blip.yaml</code> or add one above.
    </div>
  {:else}
    <div class="overflow-x-auto">
      <table class="w-full border-collapse text-[13px]">
        <thead>
          <tr class="border-b border-border text-left text-[12px] font-semibold text-muted">
            <th class="px-2.5 py-2.25">Watchlist</th>
            <th class="px-2.5 py-2.25">Feed URL</th>
            <th class="px-2.5 py-2.25">Cadence</th>
            <th class="px-2.5 py-2.25">Last Poll</th>
            <th class="px-2.5 py-2.25">Unread</th>
            <th class="px-2.5 py-2.25">Actions</th>
          </tr>
        </thead>
        <tbody>
          {#each watchlists as wl (wl.id)}
            <tr class="border-b border-border last:border-b-0">
              <td class="px-2.5 py-2.25 align-middle">
                <div class="flex flex-wrap items-center gap-1.5">
                  <a
                    href={buildEntriesHref({ status: 'unread', watchlist_id: wl.id })}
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
                    <span class="badge bg-accent/12 text-accent">#{wl.tag}</span>
                  {/if}
                </div>
              </td>

              <td
                class="max-w-85 truncate px-2.5 py-2.25 align-middle font-mono text-[11.5px] text-muted"
                title={wl.url}
              >
                {wl.url}
              </td>

              <td class="px-2.5 py-2.25 align-middle font-mono text-[11.5px]">
                {watchlistIntervalLabel(wl)}
              </td>

              <td class="px-2.5 py-2.25 align-middle">
                <div>{wl.poll.last_polled_at ? formatRelativeTime(wl.poll.last_polled_at) : 'never'}</div>
                {#if wl.poll.last_error}
                  <div class="text-[12px] text-danger" title={wl.poll.last_error}>
                    ⚠ {wl.poll.last_error}
                  </div>
                {:else if wl.poll.last_polled_at}
                  <div class="text-[11.5px] text-success">Healthy</div>
                {/if}
              </td>

              <td class="px-2.5 py-2.25 align-middle font-mono text-[11.5px]">
                <a
                  href={buildEntriesHref({ status: 'unread', watchlist_id: wl.id })}
                  class="hover:text-accent hover:underline"
                >
                  {wl.counts.unread}
                </a>
                <span class="text-dim">/ {wl.counts.total}</span>
              </td>

              <td class="px-2.5 py-2.25 align-middle">
                <div class="flex flex-wrap items-center gap-1.5">
                  <button
                    type="button"
                    class="btn btn-sm {pollState[wl.id] === 'queued'
                      ? 'btn-ok'
                      : pollState[wl.id] === 'error'
                        ? 'btn-err'
                        : ''}"
                    disabled={pollState[wl.id] === 'pending'}
                    onclick={() => handlePollSingle(wl.id)}
                  >
                    {pollState[wl.id] === 'pending'
                      ? '…'
                      : pollState[wl.id] === 'queued'
                        ? 'Queued ✓'
                        : pollState[wl.id] === 'error'
                          ? 'Err'
                          : 'Poll'}
                  </button>

                  {#if !strictMode}
                    <button
                      type="button"
                      class="btn btn-sm"
                      disabled={wl.managed_by_config}
                      title={wl.managed_by_config ? 'Edit in declarative config file' : 'Edit watchlist'}
                      onclick={() => startEdit(wl)}
                    >
                      Edit
                    </button>

                    <button type="button" class="btn btn-sm" onclick={() => handleToggleEnabled(wl)}>
                      {wl.enabled ? 'Pause' : 'Resume'}
                    </button>

                    <button
                      type="button"
                      class="btn btn-sm btn-danger"
                      disabled={wl.managed_by_config}
                      title={wl.managed_by_config
                        ? 'Remove from declarative config file to delete'
                        : 'Delete watchlist'}
                      onclick={() => handleDelete(wl)}
                    >
                      Delete
                    </button>
                  {/if}
                </div>
              </td>
            </tr>

            {#if !strictMode && !wl.managed_by_config && editingId === wl.id}
              <tr class="border-b border-border bg-bg last:border-b-0">
                <td colspan="6" class="px-3 py-3.5">
                  <form onsubmit={(ev) => handleEditSubmit(ev, wl.id)}>
                    <div class="grid grid-cols-1 gap-2.5 md:grid-cols-[2fr_1.2fr_0.8fr_0.9fr]">
                      <div class="flex flex-col gap-1">
                        <label for="edit-title-{wl.id}" class="text-[12px] text-muted">Title</label>
                        <input
                          type="text"
                          id="edit-title-{wl.id}"
                          class="input-ctrl"
                          bind:value={editTitle}
                          required
                        />
                      </div>

                      <div class="flex flex-col gap-1">
                        <label for="edit-tag-{wl.id}" class="text-[12px] text-muted">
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
                        <label for="edit-interval-{wl.id}" class="text-[12px] text-muted">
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
                        <label for="edit-url-{wl.id}" class="text-[12px] text-muted">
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

                    <div class="mt-2.5 flex flex-wrap items-center gap-2">
                      <button type="submit" class="btn btn-sm btn-primary" disabled={editSubmitting}>
                        {editSubmitting ? 'Saving…' : 'Save Changes'}
                      </button>
                      <button
                        type="button"
                        class="btn btn-sm"
                        onclick={() => {
                          editingId = null
                          editError = null
                        }}
                      >
                        Cancel
                      </button>
                      {#if editError}
                        <span class="text-[12.5px] text-danger">{editError}</span>
                      {/if}
                    </div>
                  </form>
                </td>
              </tr>
            {/if}
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>
