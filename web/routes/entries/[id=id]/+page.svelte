<script lang="ts">
  import { routes } from '#lib/routes.ts'
  import { shell } from '#lib/shell.svelte.ts'
  import EntryDetailView from '#lib/views/EntryDetailView.svelte'
  import { goto } from '$app/navigation'
  import type { PageProps } from './$types'

  let { params }: PageProps = $props()

  let backHref = $derived(shell.lastEntriesHref ?? routes.entries({ view: 'unread' }))
</script>

<EntryDetailView
  entryId={params.id}
  {backHref}
  targets={shell.targets}
  onCountsChange={(c) => shell.setCounts(c)}
  onWatchlistsRefresh={() => shell.refreshWatchlists()}
  onNavigate={(href) => goto(href)}
/>
