<script lang="ts">
  import { shell } from '#lib/shell.svelte.ts'
  import EntryDetailView from '#lib/views/EntryDetailView.svelte'
  import { page } from '$app/state'

  let entryId = $derived(Number(page.params.id))
</script>

<EntryDetailView
  {entryId}
  targets={shell.targets}
  onCountsChange={(c) => shell.setCounts(c)}
  onWatchlistsRefresh={() => shell.refreshWatchlists()}
/>
