<script lang="ts">
  import { onMount } from 'svelte'
  import { api } from './lib/api'
  import Topbar from './lib/components/Topbar.svelte'
  import { router } from './lib/router.svelte'
  import type { EntryCounts, StatusResponse, TargetSummary, Watchlist } from './lib/types'
  import EntriesView from './lib/views/EntriesView.svelte'
  import EntryDetailView from './lib/views/EntryDetailView.svelte'
  import WatchlistsView from './lib/views/WatchlistsView.svelte'

  let status = $state<StatusResponse | null>(null)
  let watchlists = $state<Watchlist[]>([])
  let targets = $state<TargetSummary[]>([])
  let counts = $state<EntryCounts>({ unread: 0, starred: 0, total: 0 })
  let showKbd = $state(false)
  let detailTitle = $state('')
  let refreshToken = $state(0)

  async function loadShellData() {
    const [st, wls, tgts] = await Promise.all([
      api.getStatus(),
      api.listWatchlists(),
      api.listTargets(),
    ])
    status = st
    counts = st.counts
    watchlists = wls
    targets = tgts
  }

  async function refreshWatchlists() {
    try {
      watchlists = await api.listWatchlists()
    } catch {
      // ignore transient background count sync failures
    }
  }

  async function handleWatchlistsChanged() {
    const [st, wls] = await Promise.all([api.getStatus(), api.listWatchlists()])
    status = st
    counts = st.counts
    watchlists = wls
  }

  onMount(() => {
    loadShellData()
  })

  let activeNav = $derived<'unread' | 'starred' | 'all' | 'watchlists'>(
    router.current.name === 'watchlists'
      ? 'watchlists'
      : router.current.name === 'entry'
        ? 'all'
        : router.current.query.starred
          ? 'starred'
          : router.current.query.status === 'unread'
            ? 'unread'
            : 'all',
  )

  $effect(() => {
    let title = 'blip'
    if (router.current.name === 'watchlists') {
      title = 'Watchlists — blip'
    } else if (router.current.name === 'entry') {
      title = detailTitle ? `${detailTitle} — blip` : 'Entry — blip'
    } else if (activeNav === 'starred') {
      title = 'Starred Releases — blip'
    } else if (activeNav === 'all') {
      title = 'All Releases — blip'
    } else {
      title = `Unread (${counts.unread}) — blip`
    }
    document.title = title
  })

  function handleGlobalKeydown(ev: KeyboardEvent) {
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
    if (ev.key === '?') {
      showKbd = !showKbd
    }
  }
</script>

<svelte:window onkeydown={handleGlobalKeydown} onclick={router.handleLinkClick} />

<Topbar
  {activeNav}
  {counts}
  {showKbd}
  onToggleKbd={() => (showKbd = !showKbd)}
  onRefreshed={() => {
    refreshToken += 1
    refreshWatchlists()
  }}
/>

<main class="mx-auto max-w-7xl px-4 pb-12">
  {#if router.current.name === 'entries'}
    <EntriesView
      query={router.current.query}
      defaultSort={status?.default_sort ?? 'newest'}
      {watchlists}
      {targets}
      {refreshToken}
      onCountsChange={(c) => (counts = c)}
      onWatchlistsRefresh={refreshWatchlists}
    />
  {:else if router.current.name === 'entry'}
    <EntryDetailView
      entryId={router.current.id}
      {targets}
      onCountsChange={(c) => (counts = c)}
      onWatchlistsRefresh={refreshWatchlists}
      onTitleChange={(t) => (detailTitle = t)}
    />
  {:else}
    <WatchlistsView {status} {watchlists} onChanged={handleWatchlistsChanged} />
  {/if}
</main>
