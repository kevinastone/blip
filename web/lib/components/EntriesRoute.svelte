<script lang="ts">
  import type { Snippet } from 'svelte'
  import { ENTRIES_DEP, type EntriesLoadResult } from '#lib/entries-load.ts'
  import { shell } from '#lib/shell.svelte.ts'
  import type { EntriesQuery } from '#lib/types.ts'
  import EntriesView from '#lib/views/EntriesView.svelte'
  import { goto, invalidate } from '$app/navigation'

  interface Props {
    data: EntriesLoadResult
    title: string
    header?: Snippet
    extraFilters?: Snippet<[EntriesQuery]>
  }

  let { data, title, header, extraFilters }: Props = $props()
</script>

<EntriesView
  query={data.query}
  initialPage={data.page}
  loadError={data.error}
  {title}
  {header}
  {extraFilters}
  defaultSort={shell.defaultSort}
  hasWatchlists={shell.watchlists.length > 0}
  targets={shell.targets}
  onCountsChange={(c) => shell.setCounts(c)}
  onWatchlistsRefresh={() => shell.refreshWatchlists()}
  onRefresh={() => invalidate(ENTRIES_DEP)}
  onNavigate={(href) => goto(href)}
/>
