<script lang="ts">
  import { copyToClipboard, matchingTargets, openLabel } from '../format'
  import type { Entry, EntryStatusFilter, TargetSummary } from '../types'
  import EntryMeta from './EntryMeta.svelte'

  export interface DispatchStatus {
    state: 'pending' | 'ok' | 'error'
    message?: string
  }

  interface Props {
    entry: Entry
    targets: TargetSummary[]
    statusContext: EntryStatusFilter
    focused?: boolean
    dispatchStates?: Record<string, DispatchStatus>
    onToggleRead: (entry: Entry) => void
    onToggleStar: (entry: Entry) => void
    onDispatch: (entry: Entry, targetId: string) => void
  }

  let {
    entry,
    targets,
    statusContext,
    focused = false,
    dispatchStates = {},
    onToggleRead,
    onToggleStar,
    onDispatch,
  }: Props = $props()

  let copied = $state(false)
  let rowTargets = $derived(matchingTargets(targets, entry))

  async function handleCopyClick(ev: MouseEvent) {
    if (!entry.download_url) return
    if (ev.metaKey || ev.ctrlKey || ev.shiftKey || ev.altKey || ev.button !== 0) {
      return
    }
    ev.preventDefault()
    await copyToClipboard(entry.download_url)
    copied = true
    setTimeout(() => {
      copied = false
    }, 1500)
  }
</script>

<article
  class="grid grid-cols-[24px_minmax(0,1fr)] items-center gap-2.5 border-b border-border px-3 py-2.25 transition-colors last:border-b-0 hover:bg-hover md:grid-cols-[28px_minmax(0,1fr)_auto] {focused
    ? 'bg-active shadow-[inset_3px_0_0_var(--color-accent)]'
    : ''} {entry.is_read ? 'opacity-58' : ''}"
  data-entry-id={entry.id}
>
  <button
    type="button"
    class="cursor-pointer border-0 bg-transparent p-0.5 text-[16px] leading-none transition-colors hover:text-warn {entry.is_starred
      ? 'text-warn'
      : 'text-dim'}"
    onclick={() => onToggleStar(entry)}
    title="Toggle star"
    aria-label="Toggle star"
  >
    {entry.is_starred ? '★' : '☆'}
  </button>

  <div class="flex min-w-0 flex-col gap-1">
    <div class="flex min-w-0 items-baseline gap-2">
      <a
        href="/entries/{entry.id}"
        class="wrap-break-word text-[14px] text-ink hover:text-accent hover:underline {entry.is_read
          ? 'font-normal'
          : 'font-semibold'}"
      >
        {entry.title}
      </a>
    </div>

    <EntryMeta {entry} {statusContext} />
  </div>

  <div class="col-start-2 mt-1 flex shrink-0 flex-wrap items-center gap-1.5 md:col-start-auto md:mt-0">
    {#each rowTargets as t (t.id)}
      <button
        type="button"
        class="btn btn-sm btn-dispatch {dispatchStates[t.id]?.state === 'ok'
          ? 'btn-ok'
          : dispatchStates[t.id]?.state === 'error'
            ? 'btn-err'
            : ''}"
        disabled={dispatchStates[t.id]?.state === 'pending'}
        onclick={() => onDispatch(entry, t.id)}
        title={dispatchStates[t.id]?.message ?? `Send to ${t.name}`}
      >
        {#if dispatchStates[t.id]?.state === 'pending'}
          Sending…
        {:else if dispatchStates[t.id]?.state === 'ok'}
          Sent ✓
        {:else if dispatchStates[t.id]?.state === 'error'}
          Failed
        {:else}
          → {t.name}
        {/if}
      </button>
    {/each}

    {#if entry.entry_url}
      <a
        href={entry.entry_url}
        class="btn btn-sm"
        target="_blank"
        rel="noopener noreferrer"
        title="Open original article / release page"
      >
        Original ↗
      </a>
    {/if}

    {#if entry.download_url}
      <a
        href={entry.download_url}
        class="btn btn-sm {copied ? 'btn-ok' : ''}"
        onclick={handleCopyClick}
        title="Left-click to copy {entry.payload_kind.toUpperCase()} URL, or right-click as a link"
      >
        {copied ? 'Copied ✓' : 'Copy Link'}
      </a>
      <a
        href={entry.download_url}
        class="btn btn-sm"
        target="_blank"
        rel="noopener noreferrer"
        title="Open {entry.payload_kind.toUpperCase()} link directly"
      >
        {openLabel(entry.payload_kind)} ↗
      </a>
    {/if}

    <button type="button" class="btn btn-sm" onclick={() => onToggleRead(entry)}>
      {entry.is_read ? 'Unread' : 'Read'}
    </button>
  </div>
</article>
