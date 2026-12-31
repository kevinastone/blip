<script lang="ts">
  import { clock } from '../clock.svelte'
  import {
    formatLocalDateTime,
    formatRelativeTime,
    formatSize,
    formatSwarm,
    payloadBadgeClasses,
  } from '../format'
  import { routes } from '../routes'
  import type { Entry, EntryView } from '../types'

  interface Props {
    entry: Entry
    view: EntryView
    class?: string
  }

  let { entry, view, class: className = '' }: Props = $props()

  let effectiveIso = $derived(entry.published_at ?? entry.discovered_at)
  let sizeLabel = $derived(formatSize(entry.size_bytes))
  let swarmLabel = $derived(formatSwarm(entry.seeders, entry.peers))
</script>

<div class="flex flex-wrap items-center gap-2 text-xs text-muted {className}">
  <span class="badge {payloadBadgeClasses(entry.payload_kind)}">
    {entry.payload_kind.toUpperCase()}
  </span>

  <a
    href={routes.entries({ scope: { kind: 'watchlist', id: entry.watchlist.id }, view })}
    class="badge border-border bg-bg font-sans font-medium text-muted transition-colors hover:border-accent hover:text-ink"
  >
    {entry.watchlist.title}
  </a>

  {#if entry.watchlist.tag}
    <a
      href={routes.entries({ scope: { kind: 'tag', tag: entry.watchlist.tag }, view })}
      class="badge bg-accent/12 text-accent hover:bg-accent/20"
    >
      #{entry.watchlist.tag}
    </a>
  {/if}

  {#if sizeLabel}
    <span class="font-mono">{sizeLabel}</span>
  {/if}

  {#if swarmLabel}
    <span class="font-mono text-success">{swarmLabel}</span>
  {/if}

  {#if entry.category}
    <span>{entry.category}</span>
  {/if}

  <time datetime={effectiveIso} title={formatLocalDateTime(effectiveIso)}>
    {formatRelativeTime(effectiveIso, clock.now)}
  </time>
</div>
