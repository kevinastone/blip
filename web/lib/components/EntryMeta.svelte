<script lang="ts">
  import { buildEntriesHref } from '../entries-query'
  import {
    formatLocalDateTime,
    formatRelativeTime,
    formatSize,
    formatSwarm,
    payloadBadgeClasses,
  } from '../format'
  import type { Entry, EntryStatusFilter } from '../types'

  interface Props {
    entry: Entry
    statusContext: EntryStatusFilter
    class?: string
  }

  let { entry, statusContext, class: className = '' }: Props = $props()

  let effectiveIso = $derived(entry.published_at ?? entry.discovered_at)
  let sizeLabel = $derived(formatSize(entry.size_bytes))
  let swarmLabel = $derived(formatSwarm(entry.seeders, entry.peers))
</script>

<div class="flex flex-wrap items-center gap-1.75 text-[12px] text-muted {className}">
  <span class="badge {payloadBadgeClasses(entry.payload_kind)}">
    {entry.payload_kind.toUpperCase()}
  </span>

  <a
    href={buildEntriesHref({ status: statusContext, watchlist_id: entry.watchlist.id })}
    class="badge border-border bg-bg font-sans font-medium text-muted transition-colors hover:border-accent hover:text-ink"
  >
    {entry.watchlist.title}
  </a>

  {#if entry.watchlist.tag}
    <a
      href={buildEntriesHref({ status: statusContext, tag: entry.watchlist.tag })}
      class="badge bg-accent/12 text-accent hover:bg-accent/20"
    >
      #{entry.watchlist.tag}
    </a>
  {/if}

  {#if sizeLabel}
    <span class="font-mono text-[11.5px]">{sizeLabel}</span>
  {/if}

  {#if swarmLabel}
    <span class="font-mono text-[11.5px] text-success">{swarmLabel}</span>
  {/if}

  {#if entry.category}
    <span>{entry.category}</span>
  {/if}

  <time datetime={effectiveIso} title={formatLocalDateTime(effectiveIso)}>
    {formatRelativeTime(effectiveIso)}
  </time>
</div>
