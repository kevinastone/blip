<script lang="ts">
  import { parseEntriesQuery } from '#lib/entries-query.ts'
  import { shell } from '#lib/shell.svelte.ts'
  import EntriesView from '#lib/views/EntriesView.svelte'
  import { goto } from '$app/navigation'
  import { page } from '$app/state'

  let query = $derived(
    parseEntriesQuery(page.url.searchParams, {
      watchlistId: page.params.id,
      view: page.params.view,
    }),
  )
</script>

<EntriesView
  {query}
  defaultSort={shell.status?.default_sort ?? 'newest'}
  watchlists={shell.watchlists}
  targets={shell.targets}
  unreadCount={shell.counts.unread}
  refreshToken={shell.refreshToken}
  onCountsChange={(c) => shell.setCounts(c)}
  onWatchlistsRefresh={() => shell.refreshWatchlists()}
  onNavigate={(href) => goto(href)}
/>
