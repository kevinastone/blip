<script lang="ts">
  import { onDestroy } from 'svelte'
  import { api } from '../api'
  import CopyLinkButton from '../components/CopyLinkButton.svelte'
  import DispatchButtons, {
    type DispatchStatus,
  } from '../components/DispatchButtons.svelte'
  import EntryMeta from '../components/EntryMeta.svelte'
  import {
    copyToClipboard,
    formatLocalDateTime,
    matchingTargets,
    openLabel,
  } from '../format'
  import { isTypingTarget } from '../keyboard'
  import { routes } from '../routes'
  import type { Entry, EntryCounts, TargetSummary } from '../types'

  interface Props {
    entryId: number
    backHref?: string
    targets: TargetSummary[]
    onCountsChange: (counts: EntryCounts) => void
    onWatchlistsRefresh: () => void
    onNavigate?: (href: string) => void
  }

  let {
    entryId,
    backHref = routes.entries({ view: 'unread' }),
    targets,
    onCountsChange,
    onWatchlistsRefresh,
    onNavigate,
  }: Props = $props()

  let entry = $state<Entry | null>(null)
  let loading = $state(true)
  let errorMsg = $state<string | null>(null)
  let actionError = $state<string | null>(null)
  let dispatchStates = $state<Record<string, DispatchStatus>>({})

  const dispatchTimers = new Map<string, ReturnType<typeof setTimeout>>()

  onDestroy(() => {
    for (const timer of dispatchTimers.values()) clearTimeout(timer)
    dispatchTimers.clear()
  })

  let entryTargets = $derived(entry ? matchingTargets(targets, entry) : [])
  let backLabel = $derived(
    backHref === routes.entries({ view: 'unread' })
      ? '← Back to Unread'
      : '← Back',
  )

  $effect(() => {
    let cancelled = false
    loading = true
    errorMsg = null
    actionError = null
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

  function setDispatchState(targetId: string, status: DispatchStatus | null) {
    const prev = dispatchTimers.get(targetId)
    if (prev !== undefined) {
      clearTimeout(prev)
      dispatchTimers.delete(targetId)
    }
    if (status === null) {
      const next = { ...dispatchStates }
      delete next[targetId]
      dispatchStates = next
    } else {
      dispatchStates = { ...dispatchStates, [targetId]: status }
    }
  }

  async function handleToggleRead() {
    if (!entry) return
    actionError = null
    try {
      const res = await api.updateEntry(entry.id, { is_read: !entry.is_read })
      entry = res.entry
      onCountsChange(res.counts)
      onWatchlistsRefresh()
    } catch (err) {
      actionError =
        err instanceof Error ? err.message : 'Failed to update read status'
    }
  }

  async function handleToggleStar() {
    if (!entry) return
    actionError = null
    try {
      const res = await api.updateEntry(entry.id, {
        is_starred: !entry.is_starred,
      })
      entry = res.entry
      onCountsChange(res.counts)
    } catch (err) {
      actionError =
        err instanceof Error ? err.message : 'Failed to update star status'
    }
  }

  async function handleDispatch(targetId: string) {
    if (!entry) return
    setDispatchState(targetId, { state: 'pending' })
    try {
      const res = await api.dispatchEntry(entry.id, targetId)
      entry = res.entry
      onCountsChange(res.counts)
      if (res.receipt.auto_marked_read) onWatchlistsRefresh()
      setDispatchState(targetId, { state: 'ok', message: res.receipt.message })
      dispatchTimers.set(
        targetId,
        setTimeout(() => setDispatchState(targetId, null), 2500),
      )
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Dispatch failed'
      setDispatchState(targetId, { state: 'error', message: msg })
      dispatchTimers.set(
        targetId,
        setTimeout(() => setDispatchState(targetId, null), 3000),
      )
    }
  }

  function handleKeydown(ev: KeyboardEvent) {
    if (isTypingTarget(ev)) return

    if (ev.key === 'Escape') {
      ev.preventDefault()
      onNavigate?.(backHref)
      return
    }
    if (!entry) return

    if (ev.key === 'm') {
      ev.preventDefault()
      void handleToggleRead()
    } else if (ev.key === 's') {
      ev.preventDefault()
      void handleToggleStar()
    } else if (ev.key === 'c' && entry.download_url) {
      ev.preventDefault()
      void copyToClipboard(entry.download_url)
    } else if (ev.key === 'd') {
      const firstTarget = entryTargets[0]
      if (firstTarget && dispatchStates[firstTarget.id]?.state !== 'pending') {
        ev.preventDefault()
        void handleDispatch(firstTarget.id)
      }
    } else if (ev.key === 'v' && entry.entry_url) {
      ev.preventDefault()
      window.open(entry.entry_url, '_blank', 'noopener')
    }
  }
</script>

<svelte:head>
  <title>{entry ? `${entry.title} — blip` : 'Entry — blip'}</title>
</svelte:head>

<svelte:window onkeydown={handleKeydown} />

{#if loading}
  <div class="mt-4 rounded-lg border border-border bg-elevated px-4 py-12 text-center text-muted">
    Loading entry…
  </div>
{:else if errorMsg || !entry}
  <div class="mt-4 rounded-lg border border-danger bg-elevated p-4 text-danger">
    <p class="mb-3">{errorMsg ?? 'Entry not found'}</p>
    <a href={backHref} class="btn btn-sm">{backLabel}</a>
  </div>
{:else}
  <div
    class="my-4 flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border bg-elevated p-3"
  >
    <div class="flex flex-wrap items-center gap-2">
      <a href={backHref} class="btn btn-sm">{backLabel}</a>
      <a
        href={routes.entries({ scope: { kind: 'watchlist', id: entry.watchlist.id }, view: 'all' })}
        class="btn btn-sm"
      >
        {entry.watchlist.title}
      </a>
    </div>

    <div class="flex flex-wrap items-center gap-1.5">
      <DispatchButtons
        targets={entryTargets}
        states={dispatchStates}
        onDispatch={handleDispatch}
      />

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
        <CopyLinkButton url={entry.download_url} payloadKind={entry.payload_kind} />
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

  {#if actionError}
    <div class="mb-4 rounded-lg border border-danger bg-elevated px-3 py-2 text-sm text-danger" role="alert">
      {actionError}
    </div>
  {/if}

  <article class="rounded-lg border border-border bg-elevated p-4">
    <h1 class="m-0 wrap-break-word text-lg leading-snug font-semibold text-ink">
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

    <EntryMeta {entry} view="all" class="mt-2" />

    <dl
      class="mt-4 grid grid-cols-[96px_minmax(0,1fr)] gap-x-3 gap-y-2 border-y border-border py-3 text-xs"
    >
      {#if entry.entry_url}
        <dt class="font-semibold text-muted">Original</dt>
        <dd class="m-0 break-all">
          <a
            href={entry.entry_url}
            target="_blank"
            rel="noopener noreferrer"
            class="font-mono text-accent hover:underline"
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
            class="font-mono text-accent hover:underline"
          >
            {entry.download_url}
          </a>
        </dd>
      {/if}

      {#if entry.infohash}
        <dt class="font-semibold text-muted">Infohash</dt>
        <dd class="m-0 break-all font-mono">{entry.infohash}</dd>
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

    <div class="mt-4">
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
