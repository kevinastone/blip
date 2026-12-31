<script lang="ts">
  import {
    formatSize,
    formatSwarm,
    payloadBadgeClasses,
    pluralize,
  } from '../format'
  import type { ParsedFeed } from '../types'
  import CopyLinkButton from './CopyLinkButton.svelte'

  interface Props {
    preview: ParsedFeed
  }

  let { preview }: Props = $props()
</script>

<div class="mb-2 text-sm text-muted">
  Parsed “{preview.title ?? 'Untitled Feed'}” — showing {preview.entries.length}
  {pluralize(preview.entries.length, 'sample entry', 'sample entries')}:
</div>
<div class="overflow-hidden rounded-lg border border-border bg-bg">
  {#each preview.entries as item (item.guid)}
    <div
      class="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-3 border-b border-border px-3 py-2 last:border-b-0"
    >
      <div class="flex min-w-0 flex-col gap-1">
        <div class="wrap-break-word text-sm font-medium text-ink">{item.title}</div>
        <div class="flex flex-wrap items-center gap-2 text-xs text-muted">
          <span class="badge {payloadBadgeClasses(item.payload_kind)}">
            {item.payload_kind.toUpperCase()}
          </span>
          {#if formatSize(item.size_bytes)}
            <span class="font-mono">{formatSize(item.size_bytes)}</span>
          {/if}
          {#if formatSwarm(item.seeders, item.peers)}
            <span class="font-mono text-success">
              {formatSwarm(item.seeders, item.peers)}
            </span>
          {/if}
        </div>
      </div>
      {#if item.download_url}
        <CopyLinkButton url={item.download_url} payloadKind={item.payload_kind} />
      {/if}
    </div>
  {/each}
</div>
