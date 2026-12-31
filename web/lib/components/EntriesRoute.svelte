<script lang="ts">
  import type { Snippet } from 'svelte'
  import { parseEntriesQuery } from '#lib/routes.ts'
  import { shell } from '#lib/shell.svelte.ts'
  import type { EntriesQuery, EntryScope } from '#lib/types.ts'
  import EntriesView from '#lib/views/EntriesView.svelte'
  import { goto } from '$app/navigation'
  import { page } from '$app/state'

  interface Props {
    entryScope: EntryScope
    view?: 'all' | 'starred'
    title: string
    header?: Snippet
    extraFilters?: Snippet<[EntriesQuery]>
  }

  let { entryScope, view, title, header, extraFilters }: Props = $props()

  let query = $derived(parseEntriesQuery(page.url.searchParams, entryScope, view))
</script>

<EntriesView
  {query}
  {title}
  {header}
  {extraFilters}
  defaultSort={shell.defaultSort}
  hasWatchlists={shell.watchlists.length > 0}
  targets={shell.targets}
  refreshToken={shell.refreshToken}
  onCountsChange={(c) => shell.setCounts(c)}
  onWatchlistsRefresh={() => shell.refreshWatchlists()}
  onNavigate={(href) => goto(href)}
/>
