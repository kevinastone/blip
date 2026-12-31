<script lang="ts">
  import { parseEntriesQuery } from '#lib/routes.ts'
  import { shell } from '#lib/shell.svelte.ts'
  import type { EntryScope } from '#lib/types.ts'
  import EntriesView from '#lib/views/EntriesView.svelte'
  import { goto } from '$app/navigation'
  import { page } from '$app/state'

  interface Props {
    entryScope: EntryScope
    view?: 'all' | 'starred'
  }

  let { entryScope, view }: Props = $props()

  let query = $derived(parseEntriesQuery(page.url.searchParams, entryScope, view))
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
