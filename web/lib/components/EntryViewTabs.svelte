<script lang="ts">
  import { ENTRY_VIEW_LIST } from '../routes'
  import type { EntryView } from '../types'

  interface Props {
    activeView: EntryView
    hrefFor: (view: EntryView) => string
  }

  let { activeView, hrefFor }: Props = $props()
</script>

<nav
  class="inline-flex h-9 shrink-0 items-center gap-0.5 rounded-md border border-border bg-surface p-0.5"
  aria-label="Entry view filter"
>
  {#each ENTRY_VIEW_LIST as view (view.id)}
    <a
      href={hrefFor(view.id)}
      aria-current={activeView === view.id ? 'page' : undefined}
      class="inline-flex h-full items-center rounded px-3 text-sm font-medium transition-colors {activeView ===
      view.id
        ? 'bg-accent font-semibold text-accent-fg'
        : 'text-muted hover:bg-hover hover:text-ink'}"
    >
      {view.label}
    </a>
  {/each}
</nav>
