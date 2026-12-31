<script lang="ts">
  import { api } from '../api'
  import EntryRow, { type DispatchStatus } from '../components/EntryRow.svelte'
  import { copyToClipboard, matchingTargets } from '../format'
  import { ENTRY_VIEWS, routes } from '../routes'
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

  let activeWatchlist = $derived.by(() => {
    if (query.scope.kind !== 'watchlist') return null
    const id = query.scope.id
    return watchlists.find((w) => w.id === id) ?? null
  })

  let pageTitle = $derived.by(() => {
    const scopeLabel =
      query.scope.kind === 'watchlist'
        ? (activeWatchlist?.title ?? `Watchlist #${query.scope.id}`)
        : query.scope.kind === 'tag'
          ? `#${query.scope.tag}`
          : null

    if (scopeLabel) {
      if (query.view === 'starred') return `${scopeLabel} · Starred`
      return query.view === 'unread' ? scopeLabel : `${scopeLabel} · All`
    }
    if (query.view === 'starred') return 'Starred Releases'
    return query.view === 'unread' ? `Unread (${unreadCount})` : 'All Releases'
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

  let viewLinks = $derived(
    ENTRY_VIEWS.map((v) => ({
      ...v,
      active: query.view === v.id,
      href: routes.entries({ ...query, view: v.id, offset: 0 }, defaultSort),
    })),
  )
  let allUrl = $derived(
    routes.entries({ ...query, view: 'all', offset: 0 }, defaultSort),
  )
  let clearUrl = $derived(
    routes.entries({ scope: query.scope, view: query.view }, defaultSort),
  )
  let prevUrl = $derived(
    routes.entries(
      { ...query, sort: effectiveSort, offset: Math.max(0, query.offset - query.limit) },
      defaultSort,
    ),
  )
  let nextUrl = $derived(
    routes.entries(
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
    onNavigate?.(routes.entries(next, defaultSort))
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
        scope: query.scope,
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
        onNavigate?.(routes.entry(focused.id))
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

{#if query.scope.kind !== 'all'}
  <div
    class="mt-4 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-elevated px-3 py-2 text-sm"
  >
    <div class="flex flex-wrap items-center gap-2">
      {#if query.scope.kind === 'watchlist'}
        <a href={routes.watchlists()} class="text-muted hover:text-ink hover:underline">Watchlists</a>
        <span class="text-dim">/</span>
        <span class="font-semibold text-ink">
          {activeWatchlist?.title ?? `Watchlist #${query.scope.id}`}
        </span>
        {#if activeWatchlist?.tag}
          <a
            href={routes.entries({ scope: { kind: 'tag', tag: activeWatchlist.tag }, view: query.view })}
            class="badge bg-accent/12 text-accent hover:bg-accent/20"
          >
            #{activeWatchlist.tag}
          </a>
        {/if}
      {:else if query.scope.kind === 'tag'}
        <a href={routes.entries({ view: query.view })} class="text-muted hover:text-ink hover:underline">
          All watchlists
        </a>
        <span class="text-dim">/</span>
        <span class="badge bg-accent/12 text-accent">#{query.scope.tag}</span>
      {/if}
    </div>
    <a href={routes.entries({ view: 'unread' })} class="text-xs text-muted hover:text-ink hover:underline">
      View all feeds
    </a>
  </div>
{/if}

<div
  class="my-4 flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border bg-elevated p-3"
>
  <nav
    class="inline-flex h-9 shrink-0 items-center gap-0.5 rounded-md border border-border bg-surface p-0.5"
    aria-label="Entry view filter"
  >
    {#each viewLinks as link (link.id)}
      <a
        href={link.href}
        aria-current={link.active ? 'page' : undefined}
        class="inline-flex h-full items-center rounded px-3 text-sm font-medium transition-colors {link.active
          ? 'bg-accent font-semibold text-accent-fg'
          : 'text-muted hover:bg-hover hover:text-ink'}"
      >
        {link.label}
      </a>
    {/each}
  </nav>

  <form class="flex flex-1 flex-wrap items-center gap-2" onsubmit={handleSearchSubmit}>
    <input
      type="text"
      bind:value={searchInput}
      placeholder="Filter releases (e.g. 2160p, x265)…"
      class="input-ctrl min-w-52"
      aria-label="Search releases"
    />

    {#if query.scope.kind !== 'watchlist' && tags.length > 0}
      <select
        class="input-ctrl"
        aria-label="Filter by tag"
        value={query.scope.kind === 'tag' ? query.scope.tag : ''}
        onchange={(ev) => {
          const val = ev.currentTarget.value
          updateQuery({ scope: val ? { kind: 'tag', tag: val } : { kind: 'all' } })
        }}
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
  <div class="mb-4 rounded-lg border border-danger bg-elevated px-3 py-2 text-sm text-danger">
    {errorMsg}
  </div>
{/if}

{#if loading && entries.length === 0}
  <div class="rounded-lg border border-border bg-elevated px-4 py-12 text-center text-muted">
    Loading entries…
  </div>
{:else if entries.length === 0}
  <div class="rounded-lg border border-border bg-elevated px-4 py-12 text-center text-muted">
    {#if watchlists.length === 0}
      <p class="mb-3">No watchlists configured yet.</p>
      <a href={routes.watchlists()} class="btn btn-primary">Add your first RSS watchlist</a>
    {:else}
      <p class="mb-3">No matching entries in this view.</p>
      {#if query.view === 'unread'}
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
        view={query.view}
        focused={idx === focusedIdx}
        dispatchStates={dispatchByEntry[entry.id]}
        onToggleRead={handleToggleRead}
        onToggleStar={handleToggleStar}
        onDispatch={handleDispatch}
      />
    {/each}
  </div>

  <div class="mt-4 flex items-center justify-between text-sm text-muted">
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
