<script lang="ts">
  import type { Snippet } from 'svelte'
  import { routes } from '../routes'

  interface Props {
    children: Snippet
  }

  let { children }: Props = $props()
</script>

<div
  class="mt-4 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-elevated px-3 py-2 text-sm"
>
  <div class="flex flex-wrap items-center gap-2">
    {@render children()}
  </div>
  <a
    href={routes.entries({ view: 'unread' })}
    class="text-xs text-muted hover:text-ink hover:underline"
  >
    View all feeds
  </a>
</div>
