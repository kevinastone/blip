<script lang="ts">
  import EntriesRoute from '#lib/components/EntriesRoute.svelte'
  import type { PageProps } from './$types'

  let { params }: PageProps = $props()
</script>

<EntriesRoute entryScope={{ kind: 'tag', tag: params.tag }} view={params.view} />
