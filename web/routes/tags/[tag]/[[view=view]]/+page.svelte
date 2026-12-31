<script lang="ts">
  import EntriesRoute from '#lib/components/EntriesRoute.svelte'
  import ScopeHeader from '#lib/components/ScopeHeader.svelte'
  import TagFilterSelect from '#lib/components/TagFilterSelect.svelte'
  import { routes, scopedEntriesTitle } from '#lib/routes.ts'
  import { shell } from '#lib/shell.svelte.ts'
  import type { EntryView } from '#lib/types.ts'
  import { goto } from '$app/navigation'
  import type { PageProps } from './$types'

  let { params }: PageProps = $props()

  let view = $derived<EntryView>(params.view ?? 'unread')
  let title = $derived(scopedEntriesTitle(`#${params.tag}`, view))
</script>

<EntriesRoute entryScope={{ kind: 'tag', tag: params.tag }} view={params.view} {title}>
  {#snippet header()}
    <ScopeHeader>
      <a href={routes.entries({ view })} class="text-muted hover:text-ink hover:underline">
        All watchlists
      </a>
      <span class="text-dim">/</span>
      <span class="badge bg-accent/12 text-accent">#{params.tag}</span>
    </ScopeHeader>
  {/snippet}

  {#snippet extraFilters(query)}
    <TagFilterSelect
      tags={shell.tags}
      value={params.tag}
      onChange={(tag) =>
        goto(
          routes.entries(
            {
              ...query,
              scope: tag ? { kind: 'tag', tag } : { kind: 'all' },
              offset: 0,
            },
            shell.defaultSort,
          ),
        )}
    />
  {/snippet}
</EntriesRoute>
