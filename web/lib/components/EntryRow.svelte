<script lang="ts">
  import { matchingTargets, openLabel } from '../format'
  import { routes } from '../routes'
  import type { Entry, EntryView, TargetSummary } from '../types'
  import CopyLinkButton from './CopyLinkButton.svelte'
  import DispatchButtons, { type DispatchStatus } from './DispatchButtons.svelte'
  import EntryMeta from './EntryMeta.svelte'

  interface Props {
    entry: Entry
    targets: TargetSummary[]
    view: EntryView
    focused?: boolean
    dispatchStates?: Record<string, DispatchStatus>
    onToggleRead: (entry: Entry) => void
    onToggleStar: (entry: Entry) => void
    onDispatch: (entry: Entry, targetId: string) => void
  }

  let {
    entry,
    targets,
    view,
    focused = false,
    dispatchStates = {},
    onToggleRead,
    onToggleStar,
    onDispatch,
  }: Props = $props()

  let rowTargets = $derived(matchingTargets(targets, entry))
</script>

<article
  class="grid grid-cols-[24px_minmax(0,1fr)] items-center gap-3 border-b border-border px-3 py-2 transition-colors last:border-b-0 hover:bg-hover md:grid-cols-[28px_minmax(0,1fr)_auto] {focused
    ? 'bg-active shadow-[inset_3px_0_0_var(--color-accent)]'
    : ''} {entry.is_read ? 'opacity-58' : ''}"
  data-entry-id={entry.id}
>
  <button
    type="button"
    class="cursor-pointer border-0 bg-transparent p-0.5 text-base leading-none transition-colors hover:text-warn {entry.is_starred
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
        href={routes.entry(entry.id)}
        class="wrap-break-word text-sm text-ink hover:text-accent hover:underline {entry.is_read
          ? 'font-normal'
          : 'font-semibold'}"
      >
        {entry.title}
      </a>
    </div>

    <EntryMeta {entry} {view} />
  </div>

  <div class="col-start-2 mt-1 flex shrink-0 flex-wrap items-center gap-1.5 md:col-start-auto md:mt-0">
    <DispatchButtons
      targets={rowTargets}
      states={dispatchStates}
      onDispatch={(targetId) => onDispatch(entry, targetId)}
    />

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
      <CopyLinkButton url={entry.download_url} payloadKind={entry.payload_kind} />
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
