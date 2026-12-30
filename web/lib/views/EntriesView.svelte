<script lang="ts">
  import { api } from '../api'
  import EntryRow, { type DispatchStatus } from '../components/EntryRow.svelte'
  import { buildEntriesHref } from '../entries-query'
  import { copyToClipboard, matchingTargets } from '../format'
  import type {
    EntriesQuery,
    Entry,
    EntryCounts,
    EntrySortOrder,
    TargetSummary,
    Watchlist,
  } from '../types'

  interface Props {
    query: EntriesQuery
    defaultSort: EntrySortOrder
    watchlists: Watchlist[]
    targets: TargetSummary[]
    unreadCount?: number
    refreshToken: number
    onCountsChange: (counts: EntryCounts) => void
    onWatchlistsRefresh: () => void
    onNavigate?: (href: string) => void
  }

  let {
    query,
    defaultSort,
    watchlists,
    targets,
    unreadCount = 0,
    refreshToken,
    onCountsChange,
    onWatchlistsRefresh,
    onNavigate,
  }: Props = $props()

  let activeWatchlist = $derived(
    query.watchlist_id !== null
      ? (watchlists.find((w) => w.id === query.watchlist_id) ?? null)
      : null,
  )

  let pageTitle = $derived.by(() => {
    const scope = activeWatchlist
      ? activeWatchlist.title
      : query.tag
        ? `#${query.tag}`
        : null
    if (scope) {
      if (query.starred) return `${scope} · Starred`
      return query.status === 'unread' ? scope : `${scope} · All`
    }
    if (query.starred) return 'Starred Releases'
    return query.status === 'unread' ? `Unread (${unreadCount})` : 'All Releases'
  })

  let entries = $state<Entry[]>([])
  let totalMatching = $state(0)
  let loading = $state(true)
  let errorMsg = $state<string | null>(null)
  let searchInput = $state('')
  let markingRead = $state(false)
  let focusedIdx = $state(-1)
  let dispatchByEntry = $state<Record<number, Record<string, DispatchStatus>>>({})

  $effect(() => {
    searchInput = query.q
  })

  let effectiveSort = $derived<EntrySortOrder>(query.sort ?? defaultSort)

  let tags = $derived(
    Array.from(
      new Set(
        watchlists
          .map((w) => w.tag)
          .filter((t): t is string => Boolean(t?.trim())),
      ),
    ).sort((a, b) => a.localeCompare(b)),
  )

  let hasActiveFilters = $derived(
    query.q !== '' || effectiveSort !== defaultSort,
  )

  let maxVisibleId = $derived(
    entries.reduce((max, e) => Math.max(e.id, max), 0),
  )
  let hasUnreadInView = $derived(entries.some((e) => !e.is_read))
  let hasPrev = $derived(query.offset > 0)
  let hasNext = $derived(query.offset + query.limit < totalMatching)

  let unreadUrl = $derived(
    buildEntriesHref(
      { ...query, status: 'unread', starred: false, offset: 0 },
      defaultSort,
    ),
  )
  let starredUrl = $derived(
    buildEntriesHref(
      { ...query, status: 'all', starred: true, offset: 0 },
      defaultSort,
    ),
  )
  let allUrl = $derived(
    buildEntriesHref(
      { ...query, status: 'all', starred: false, offset: 0 },
      defaultSort,
    ),
  )
  let clearUrl = $derived(
    buildEntriesHref(
      {
        status: query.status,
        starred: query.starred,
        watchlist_id: query.watchlist_id,
        tag: query.tag,
      },
      defaultSort,
    ),
  )
  let prevUrl = $derived(
    buildEntriesHref(
      { ...query, sort: effectiveSort, offset: Math.max(0, query.offset - query.limit) },
      defaultSort,
    ),
  )
  let nextUrl = $derived(
    buildEntriesHref(
      { ...query, sort: effectiveSort, offset: query.offset + query.limit },
      defaultSort,
    ),
  )

  let fetchSeq = 0

  async function loadEntries(q: EntriesQuery) {
    const seq = ++fetchSeq
    loading = true
    errorMsg = null
    try {
      const page = await api.listEntries(q)
      if (seq !== fetchSeq) return
      entries = page.entries
      totalMatching = page.total_matching
      onCountsChange(page.counts)
      focusedIdx = -1
    } catch (err) {
      if (seq !== fetchSeq) return
      errorMsg = err instanceof Error ? err.message : 'Failed to load entries'
    } finally {
      if (seq === fetchSeq) loading = false
    }
  }

  $effect(() => {
    void refreshToken
    loadEntries(query)
  })

  function updateQuery(patch: Partial<EntriesQuery>) {
    const next: EntriesQuery = {
      ...query,
      ...patch,
      offset: patch.offset ?? 0,
    }
    onNavigate?.(buildEntriesHref(next, defaultSort))
  }

  function handleSearchSubmit(ev: SubmitEvent) {
    ev.preventDefault()
    updateQuery({ q: searchInput.trim() })
  }

  async function handleToggleRead(entry: Entry) {
    try {
      const res = await api.updateEntry(entry.id, { is_read: !entry.is_read })
      entries = entries.map((e) => (e.id === entry.id ? res.entry : e))
      onCountsChange(res.counts)
      onWatchlistsRefresh()
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : 'Failed to update read status'
    }
  }

  async function handleToggleStar(entry: Entry) {
    try {
      const res = await api.updateEntry(entry.id, { is_starred: !entry.is_starred })
      entries = entries.map((e) => (e.id === entry.id ? res.entry : e))
      onCountsChange(res.counts)
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : 'Failed to update star status'
    }
  }

  function setDispatchStatus(entryId: number, targetId: string, status: DispatchStatus | null) {
    const existing = { ...(dispatchByEntry[entryId] ?? {}) }
    if (status === null) {
      delete existing[targetId]
    } else {
      existing[targetId] = status
    }
    dispatchByEntry = { ...dispatchByEntry, [entryId]: existing }
  }

  async function handleDispatch(entry: Entry, targetId: string) {
    setDispatchStatus(entry.id, targetId, { state: 'pending' })
    try {
      const res = await api.dispatchEntry(entry.id, targetId)
      entries = entries.map((e) => (e.id === entry.id ? res.entry : e))
      onCountsChange(res.counts)
      if (res.receipt.auto_marked_read) {
        onWatchlistsRefresh()
      }
      setDispatchStatus(entry.id, targetId, { state: 'ok', message: res.receipt.message })
      setTimeout(() => setDispatchStatus(entry.id, targetId, null), 2500)
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Dispatch failed'
      setDispatchStatus(entry.id, targetId, { state: 'error', message: msg })
      setTimeout(() => setDispatchStatus(entry.id, targetId, null), 3000)
    }
  }

  async function handleMarkVisibleRead() {
    if (markingRead || maxVisibleId <= 0) return
    markingRead = true
    try {
      const res = await api.bulkMarkRead({
        before_id: maxVisibleId,
        watchlist_id: query.watchlist_id ?? undefined,
        tag: query.tag || undefined,
        query: query.q || undefined,
      })
      onCountsChange(res.counts)
      onWatchlistsRefresh()
      await loadEntries(query)
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : 'Failed to mark entries read'
    } finally {
      markingRead = false
    }
  }

  function focusRow(idx: number) {
    if (!entries.length) return
    focusedIdx = Math.max(0, Math.min(idx, entries.length - 1))
    const targetId = entries[focusedIdx].id
    requestAnimationFrame(() => {
      document
        .querySelector(`[data-entry-id="${targetId}"]`)
        ?.scrollIntoView({ block: 'nearest' })
    })
  }

  function handleKeydown(ev: KeyboardEvent) {
    const tag = (ev.target as HTMLElement | null)?.tagName ?? ''
    if (
      tag === 'INPUT' ||
      tag === 'SELECT' ||
      tag === 'TEXTAREA' ||
      ev.metaKey ||
      ev.ctrlKey ||
      ev.altKey
    ) {
      return
    }
    if (!entries.length) return

    if (ev.key === 'j') {
      ev.preventDefault()
      focusRow(focusedIdx + 1)
    } else if (ev.key === 'k') {
      ev.preventDefault()
      focusRow(focusedIdx <= 0 ? 0 : focusedIdx - 1)
    } else if (focusedIdx >= 0 && entries[focusedIdx]) {
      const focused = entries[focusedIdx]
      if (ev.key === 'm') {
        ev.preventDefault()
        handleToggleRead(focused)
      } else if (ev.key === 's') {
        ev.preventDefault()
        handleToggleStar(focused)
      } else if (ev.key === 'c' && focused.download_url) {
        ev.preventDefault()
        copyToClipboard(focused.download_url)
      } else if (ev.key === 'd') {
        const firstTarget = matchingTargets(targets, focused)[0]
        if (firstTarget && dispatchByEntry[focused.id]?.[firstTarget.id]?.state !== 'pending') {
          ev.preventDefault()
          handleDispatch(focused, firstTarget.id)
        }
      } else if (ev.key === 'Enter' || ev.key === 'o') {
        ev.preventDefault()
        onNavigate?.(`/entries/${focused.id}`)
      } else if (ev.key === 'v' && focused.entry_url) {
        ev.preventDefault()
        window.open(focused.entry_url, '_blank', 'noopener')
      }
    }
  }
</script>

<svelte:head>
  <title>{pageTitle} — blip</title>
</svelte:head>

<svelte:window onkeydown={handleKeydown} />

{#if query.watchlist_id !== null || query.tag}
  <div
    class="mt-3.5 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-elevated px-3 py-2 text-[13px]"
  >
    <div class="flex flex-wrap items-center gap-2">
      {#if query.watchlist_id !== null}
        <a href="/watchlists" class="text-muted hover:text-ink hover:underline">Watchlists</a>
        <span class="text-dim">/</span>
        <span class="font-semibold text-ink">
          {activeWatchlist?.title ?? `Watchlist #${query.watchlist_id}`}
        </span>
        {#if activeWatchlist?.tag}
          <a
            href={buildEntriesHref({ status: query.status, starred: query.starred, tag: activeWatchlist.tag })}
            class="badge bg-accent/12 text-accent hover:bg-accent/20"
          >
            #{activeWatchlist.tag}
          </a>
        {/if}
      {:else if query.tag}
        <a href="/" class="text-muted hover:text-ink hover:underline">All watchlists</a>
        <span class="text-dim">/</span>
        <span class="badge bg-accent/12 text-accent">#{query.tag}</span>
      {/if}
    </div>
    <a href="/" class="text-[12px] text-muted hover:text-ink hover:underline">
      View all feeds
    </a>
  </div>
{/if}

<div
  class="my-3.5 flex flex-wrap items-center justify-between gap-2.5 rounded-lg border border-border bg-elevated px-3 py-2.5"
>
  <nav
    class="inline-flex h-8.5 shrink-0 items-center gap-0.5 rounded-md border border-border bg-surface p-0.5"
    aria-label="Entry view filter"
  >
    <a
      href={unreadUrl}
      class="inline-flex h-full items-center rounded px-2.5 text-[12.5px] font-medium transition-colors {!query.starred &&
      query.status === 'unread'
        ? 'bg-accent font-semibold text-accent-fg'
        : 'text-muted hover:bg-hover hover:text-ink'}"
    >
      Unread
    </a>
    <a
      href={starredUrl}
      class="inline-flex h-full items-center rounded px-2.5 text-[12.5px] font-medium transition-colors {query.starred
        ? 'bg-accent font-semibold text-accent-fg'
        : 'text-muted hover:bg-hover hover:text-ink'}"
    >
      Starred
    </a>
    <a
      href={allUrl}
      class="inline-flex h-full items-center rounded px-2.5 text-[12.5px] font-medium transition-colors {!query.starred &&
      query.status !== 'unread'
        ? 'bg-accent font-semibold text-accent-fg'
        : 'text-muted hover:bg-hover hover:text-ink'}"
    >
      All
    </a>
  </nav>

  <form class="flex flex-1 flex-wrap items-center gap-2" onsubmit={handleSearchSubmit}>
    <input
      type="text"
      bind:value={searchInput}
      placeholder="Filter releases (e.g. 2160p, x265)…"
      class="input-ctrl min-w-52"
      aria-label="Search releases"
    />

    {#if query.watchlist_id === null && tags.length > 0}
      <select
        class="input-ctrl"
        aria-label="Filter by tag"
        value={query.tag}
        onchange={(ev) => updateQuery({ tag: ev.currentTarget.value })}
      >
        <option value="">All tags</option>
        {#each tags as t (t)}
          <option value={t}>{t}</option>
        {/each}
      </select>
    {/if}

    <select
      class="input-ctrl min-w-44"
      aria-label="Sort order"
      value={effectiveSort}
      onchange={(ev) => updateQuery({ sort: ev.currentTarget.value as EntrySortOrder })}
    >
      <option value="newest">Newest first</option>
      <option value="oldest">Oldest first</option>
      <option value="discovered_newest">Recently discovered</option>
      <option value="discovered_oldest">Earliest discovered</option>
    </select>

    <button type="submit" class="btn">Filter</button>
    {#if hasActiveFilters}
      <a href={clearUrl} class="btn">Clear</a>
    {/if}
  </form>

  {#if maxVisibleId > 0 && hasUnreadInView}
    <button
      type="button"
      class="btn"
      disabled={markingRead}
      onclick={handleMarkVisibleRead}
    >
      {markingRead ? 'Marking…' : '✓ Mark Matching Read'}
    </button>
  {/if}
</div>

{#if errorMsg}
  <div class="mb-3 rounded-lg border border-danger bg-elevated px-3 py-2.5 text-[13px] text-danger">
    {errorMsg}
  </div>
{/if}

{#if loading && entries.length === 0}
  <div class="rounded-lg border border-border bg-elevated px-5 py-11 text-center text-muted">
    Loading entries…
  </div>
{:else if entries.length === 0}
  <div class="rounded-lg border border-border bg-elevated px-5 py-11 text-center text-muted">
    {#if watchlists.length === 0}
      <p class="mb-3">No watchlists configured yet.</p>
      <a href="/watchlists" class="btn btn-primary">Add your first RSS watchlist</a>
    {:else}
      <p class="mb-3">No matching entries in this view.</p>
      {#if query.status === 'unread'}
        <a href={allUrl} class="btn">Show all entries</a>
      {/if}
    {/if}
  </div>
{:else}
  <div class="overflow-hidden rounded-lg border border-border bg-elevated">
    {#each entries as entry, idx (entry.id)}
      <EntryRow
        {entry}
        {targets}
        statusContext={query.status}
        focused={idx === focusedIdx}
        dispatchStates={dispatchByEntry[entry.id]}
        onToggleRead={handleToggleRead}
        onToggleStar={handleToggleStar}
        onDispatch={handleDispatch}
      />
    {/each}
  </div>

  <div class="mt-3.5 flex items-center justify-between text-[13px] text-muted">
    <span>Showing {entries.length} of {totalMatching} entries</span>
    <div class="flex items-center gap-2">
      {#if hasPrev}
        <a href={prevUrl} class="btn btn-sm">← Previous</a>
      {/if}
      {#if hasNext}
        <a href={nextUrl} class="btn btn-sm">Next →</a>
      {/if}
    </div>
  </div>
{/if}
