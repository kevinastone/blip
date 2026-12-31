<script lang="ts">
  import { shell } from '#lib/shell.svelte.ts'
  import EntryDetailView from '#lib/views/EntryDetailView.svelte'
  import type { PageProps } from './$types'

  let { params }: PageProps = $props()
</script>

<EntryDetailView
  entryId={params.id}
  targets={shell.targets}
  onCountsChange={(c) => shell.setCounts(c)}
  onWatchlistsRefresh={() => shell.refreshWatchlists()}
/>
