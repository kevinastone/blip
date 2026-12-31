<script lang="ts">
  import { api } from '../api'
  import { clock } from '../clock.svelte'
  import { formatRelativeTime, watchlistIntervalLabel } from '../format'
  import { routes } from '../routes'
  import type { Watchlist } from '../types'
  import AsyncActionButton from './AsyncActionButton.svelte'
  import WatchlistEditRow from './WatchlistEditRow.svelte'

  interface Props {
    watchlist: Watchlist
    strictMode: boolean
    defaultIntervalSecs: number
    editing: boolean
    onToggleEdit: () => void
    onToggleEnabled: (wl: Watchlist) => void
    onDelete: (wl: Watchlist) => void
    onSaved: () => Promise<void>
  }

  let {
    watchlist: wl,
    strictMode,
    defaultIntervalSecs,
    editing,
    onToggleEdit,
    onToggleEnabled,
    onDelete,
    onSaved,
  }: Props = $props()
</script>

<tr class="border-b border-border last:border-b-0">
  <td class="px-3 py-2 align-middle">
    <div class="flex flex-wrap items-center gap-1.5">
      <a
        href={routes.entries({ scope: { kind: 'watchlist', id: wl.id }, view: 'unread' })}
        class="font-semibold text-ink hover:text-accent hover:underline"
      >
        {wl.title}
      </a>
      {#if wl.managed_by_config}
        <span
          class="badge bg-warn/14 text-warn"
          title="Managed declaratively via config file"
        >
          CONFIG
        </span>
      {/if}
      {#if !wl.enabled}
        <span class="badge border-border bg-hover text-muted">PAUSED</span>
      {/if}
      {#if wl.tag}
        <a
          href={routes.entries({ scope: { kind: 'tag', tag: wl.tag }, view: 'unread' })}
          class="badge bg-accent/12 text-accent hover:bg-accent/20"
        >
          #{wl.tag}
        </a>
      {/if}
    </div>
  </td>

  <td
    class="max-w-85 truncate px-3 py-2 align-middle font-mono text-xs text-muted"
    title={wl.url}
  >
    {wl.url}
  </td>

  <td class="px-3 py-2 align-middle font-mono text-xs">
    {watchlistIntervalLabel(wl)}
  </td>

  <td class="px-3 py-2 align-middle">
    <div>
      {wl.poll.last_polled_at
        ? formatRelativeTime(wl.poll.last_polled_at, clock.now)
        : 'never'}
    </div>
    {#if wl.poll.last_error}
      <div class="text-xs text-danger" title={wl.poll.last_error}>
        ⚠ {wl.poll.last_error}
      </div>
    {:else if wl.poll.last_polled_at}
      <div class="text-xs text-success">Healthy</div>
    {/if}
  </td>

  <td class="px-3 py-2 align-middle font-mono text-xs">
    <a
      href={routes.entries({ scope: { kind: 'watchlist', id: wl.id }, view: 'unread' })}
      class="hover:text-accent hover:underline"
    >
      {wl.counts.unread}
    </a>
    <span class="text-dim">/ {wl.counts.total}</span>
  </td>

  <td class="px-3 py-2 align-middle">
    <div class="flex flex-wrap items-center gap-1.5">
      <AsyncActionButton
        action={() => api.refreshWatchlist(wl.id)}
        idleLabel="Poll"
        pendingLabel="…"
        okLabel="Queued ✓"
        errorLabel="Err"
      />

      {#if !strictMode}
        <button
          type="button"
          class="btn btn-sm"
          disabled={wl.managed_by_config}
          title={wl.managed_by_config ? 'Edit in declarative config file' : 'Edit watchlist'}
          onclick={onToggleEdit}
        >
          Edit
        </button>

        <button type="button" class="btn btn-sm" onclick={() => onToggleEnabled(wl)}>
          {wl.enabled ? 'Pause' : 'Resume'}
        </button>

        <button
          type="button"
          class="btn btn-sm btn-danger"
          disabled={wl.managed_by_config}
          title={wl.managed_by_config
            ? 'Remove from declarative config file to delete'
            : 'Delete watchlist'}
          onclick={() => onDelete(wl)}
        >
          Delete
        </button>
      {/if}
    </div>
  </td>
</tr>

{#if !strictMode && !wl.managed_by_config && editing}
  <WatchlistEditRow
    watchlist={wl}
    {defaultIntervalSecs}
    onCancel={onToggleEdit}
    {onSaved}
  />
{/if}
