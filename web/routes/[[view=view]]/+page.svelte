<script lang="ts">
  import EntriesRoute from '#lib/components/EntriesRoute.svelte'
  import TagFilterSelect from '#lib/components/TagFilterSelect.svelte'
  import { globalEntriesTitle, routes } from '#lib/routes.ts'
  import { shell } from '#lib/shell.svelte.ts'
  import { goto } from '$app/navigation'
  import type { PageProps } from './$types'

  let { data }: PageProps = $props()

  let title = $derived(
    globalEntriesTitle(data.query.view, shell.counts.unread),
  )
</script>

<EntriesRoute {data} {title}>
  {#snippet extraFilters(query)}
    <TagFilterSelect
      tags={shell.tags}
      value=""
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
