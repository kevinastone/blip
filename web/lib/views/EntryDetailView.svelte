<script lang="ts">
  import { api } from '../api'
  import EntryMeta from '../components/EntryMeta.svelte'
  import type { DispatchStatus } from '../components/EntryRow.svelte'
  import { buildEntriesHref } from '../entries-query'
  import { copyToClipboard, formatLocalDateTime, matchingTargets, openLabel } from '../format'
  import type { Entry, EntryCounts, TargetSummary } from '../types'

  interface Props {
    entryId: number
    targets: TargetSummary[]
    onCountsChange: (counts: EntryCounts) => void
    onWatchlistsRefresh: () => void
  }

  let { entryId, targets, onCountsChange, onWatchlistsRefresh }: Props = $props()

  let entry = $state<Entry | null>(null)
  let loading = $state(true)
  let errorMsg = $state<string | null>(null)
  let copied = $state(false)
  let dispatchStates = $state<Record<string, DispatchStatus>>({})

  let entryTargets = $derived(entry ? matchingTargets(targets, entry) : [])

  $effect(() => {
    let cancelled = false
    loading = true
    errorMsg = null
    api
      .getEntry(entryId)
      .then((data) => {
        if (cancelled) return
        entry = data
      })
      .catch((err) => {
        if (cancelled) return
        errorMsg = err instanceof Error ? err.message : 'Failed to load entry'
      })
      .finally(() => {
        if (!cancelled) loading = false
      })
    return () => {
      cancelled = true
    }
  })

  async function handleToggleRead() {
    if (!entry) return
    const res = await api.updateEntry(entry.id, { is_read: !entry.is_read })
    entry = res.entry
    onCountsChange(res.counts)
    onWatchlistsRefresh()
  }

  async function handleToggleStar() {
    if (!entry) return
    const res = await api.updateEntry(entry.id, { is_starred: !entry.is_starred })
    entry = res.entry
    onCountsChange(res.counts)
  }

  async function handleDispatch(targetId: string) {
    if (!entry) return
    dispatchStates = { ...dispatchStates, [targetId]: { state: 'pending' } }
    try {
      const res = await api.dispatchEntry(entry.id, targetId)
      entry = res.entry
      onCountsChange(res.counts)
      if (res.receipt.auto_marked_read) onWatchlistsRefresh()
      dispatchStates = {
        ...dispatchStates,
        [targetId]: { state: 'ok', message: res.receipt.message },
      }
      setTimeout(() => {
        const next = { ...dispatchStates }
        delete next[targetId]
        dispatchStates = next
      }, 2500)
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Dispatch failed'
      dispatchStates = { ...dispatchStates, [targetId]: { state: 'error', message: msg } }
      setTimeout(() => {
        const next = { ...dispatchStates }
        delete next[targetId]
        dispatchStates = next
      }, 3000)
    }
  }

  async function handleCopyClick(ev: MouseEvent) {
    if (!entry?.download_url) return
    if (ev.metaKey || ev.ctrlKey || ev.shiftKey || ev.altKey || ev.button !== 0) {
      return
    }
    ev.preventDefault()
    await copyToClipboard(entry.download_url)
    copied = true
    setTimeout(() => {
      copied = false
    }, 1500)
  }
</script>

<svelte:head>
  <title>{entry ? `${entry.title} — blip` : 'Entry — blip'}</title>
</svelte:head>

{#if loading}
  <div class="mt-3.5 rounded-lg border border-border bg-elevated px-5 py-11 text-center text-muted">
    Loading entry…
  </div>
{:else if errorMsg || !entry}
  <div class="mt-3.5 rounded-lg border border-danger bg-elevated px-4 py-4 text-danger">
    <p class="mb-3">{errorMsg ?? 'Entry not found'}</p>
    <a href="/" class="btn btn-sm">← Back to Unread</a>
  </div>
{:else}
  <div
    class="my-3.5 flex flex-wrap items-center justify-between gap-2.5 rounded-lg border border-border bg-elevated px-3 py-2.5"
  >
    <div class="flex flex-wrap items-center gap-2">
      <a href="/" class="btn btn-sm">← Back to Unread</a>
      <a href={buildEntriesHref({ status: 'all', watchlist_id: entry.watchlist.id })} class="btn btn-sm">
        {entry.watchlist.title}
      </a>
    </div>

    <div class="flex flex-wrap items-center gap-1.5">
      {#each entryTargets as t (t.id)}
        <button
          type="button"
          class="btn btn-sm btn-dispatch {dispatchStates[t.id]?.state === 'ok'
            ? 'btn-ok'
            : dispatchStates[t.id]?.state === 'error'
              ? 'btn-err'
              : ''}"
          disabled={dispatchStates[t.id]?.state === 'pending'}
          onclick={() => handleDispatch(t.id)}
          title={dispatchStates[t.id]?.message ?? `Send to ${t.name}`}
        >
          {#if dispatchStates[t.id]?.state === 'pending'}
            Sending…
          {:else if dispatchStates[t.id]?.state === 'ok'}
            Sent ✓
          {:else if dispatchStates[t.id]?.state === 'error'}
            Failed
          {:else}
            → {t.name}
          {/if}
        </button>
      {/each}

      {#if entry.entry_url}
        <a
          href={entry.entry_url}
          class="btn btn-sm btn-primary"
          target="_blank"
          rel="noopener noreferrer"
        >
          Original ↗
        </a>
      {/if}

      {#if entry.download_url}
        <a
          href={entry.download_url}
          class="btn btn-sm {copied ? 'btn-ok' : ''}"
          onclick={handleCopyClick}
          title="Left-click to copy {entry.payload_kind.toUpperCase()} URL, or right-click as a link"
        >
          {copied ? 'Copied ✓' : 'Copy Link'}
        </a>
        <a
          href={entry.download_url}
          class="btn btn-sm"
          target="_blank"
          rel="noopener noreferrer"
        >
          {openLabel(entry.payload_kind)} ↗
        </a>
      {/if}

      <button
        type="button"
        class="btn btn-sm {entry.is_starred ? 'border-warn/60 text-warn' : ''}"
        onclick={handleToggleStar}
      >
        {entry.is_starred ? '★ Starred' : '☆ Star'}
      </button>

      <button type="button" class="btn btn-sm" onclick={handleToggleRead}>
        {entry.is_read ? 'Mark Unread' : 'Mark Read'}
      </button>
    </div>
  </div>

  <article class="rounded-lg border border-border bg-elevated px-4 py-3.5">
    <h1 class="m-0 wrap-break-word text-[18px] leading-snug font-semibold text-ink">
      {#if entry.entry_url}
        <a
          href={entry.entry_url}
          target="_blank"
          rel="noopener noreferrer"
          class="hover:text-accent hover:underline"
        >
          {entry.title}
        </a>
      {:else}
        {entry.title}
      {/if}
    </h1>

    <EntryMeta {entry} statusContext="all" class="mt-2" />

    <dl
      class="mt-3.5 grid grid-cols-[96px_minmax(0,1fr)] gap-x-3 gap-y-1.5 border-y border-border py-3 text-[12.5px]"
    >
      {#if entry.entry_url}
        <dt class="font-semibold text-muted">Original</dt>
        <dd class="m-0 break-all">
          <a
            href={entry.entry_url}
            target="_blank"
            rel="noopener noreferrer"
            class="font-mono text-[12px] text-accent hover:underline"
          >
            {entry.entry_url}
          </a>
        </dd>
      {/if}

      {#if entry.download_url}
        <dt class="font-semibold text-muted">Download</dt>
        <dd class="m-0 break-all">
          <a
            href={entry.download_url}
            target="_blank"
            rel="noopener noreferrer"
            class="font-mono text-[12px] text-accent hover:underline"
          >
            {entry.download_url}
          </a>
        </dd>
      {/if}

      {#if entry.infohash}
        <dt class="font-semibold text-muted">Infohash</dt>
        <dd class="m-0 break-all font-mono text-[11.5px]">{entry.infohash}</dd>
      {/if}

      {#if entry.published_at}
        <dt class="font-semibold text-muted">Published</dt>
        <dd class="m-0">
          <time datetime={entry.published_at}>{formatLocalDateTime(entry.published_at)}</time>
        </dd>
      {/if}

      <dt class="font-semibold text-muted">Discovered</dt>
      <dd class="m-0">
        <time datetime={entry.discovered_at}>{formatLocalDateTime(entry.discovered_at)}</time>
      </dd>
    </dl>

    <div class="mt-3.5">
      {#if entry.summary}
        {#if 'html' in entry.summary}
          <!-- eslint-disable-next-line svelte/no-at-html-tags -- server-side ammonia sanitized HTML -->
          <div class="prose">{@html entry.summary.html}</div>
        {:else}
          <div class="prose whitespace-pre-line">{entry.summary.plaintext}</div>
        {/if}
      {:else}
        <p class="m-0 text-muted">No description or article body was provided in this RSS feed item.</p>
      {/if}
    </div>
  </article>
{/if}
