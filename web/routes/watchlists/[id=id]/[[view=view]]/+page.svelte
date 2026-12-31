<script lang="ts">
  import EntriesRoute from '#lib/components/EntriesRoute.svelte'
  import ScopeHeader from '#lib/components/ScopeHeader.svelte'
  import { routes, scopedEntriesTitle } from '#lib/routes.ts'
  import { shell } from '#lib/shell.svelte.ts'
  import type { EntryView } from '#lib/types.ts'
  import type { PageProps } from './$types'

  let { params }: PageProps = $props()

  let view = $derived<EntryView>(params.view ?? 'unread')
  let watchlist = $derived(shell.watchlistById(params.id))
  let label = $derived(watchlist?.title ?? `Watchlist #${params.id}`)
  let title = $derived(scopedEntriesTitle(label, view))
</script>

<EntriesRoute entryScope={{ kind: 'watchlist', id: params.id }} view={params.view} {title}>
  {#snippet header()}
    <ScopeHeader>
      <a href={routes.watchlists()} class="text-muted hover:text-ink hover:underline">
        Watchlists
      </a>
      <span class="text-dim">/</span>
      <span class="font-semibold text-ink">{label}</span>
      {#if watchlist?.tag}
        <a
          href={routes.entries({ scope: { kind: 'tag', tag: watchlist.tag }, view })}
          class="badge bg-accent/12 text-accent hover:bg-accent/20"
        >
          #{watchlist.tag}
        </a>
      {/if}
    </ScopeHeader>
  {/snippet}
</EntriesRoute>
