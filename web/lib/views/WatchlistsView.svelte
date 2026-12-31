<script lang="ts">
  import AddWatchlistForm from '../components/AddWatchlistForm.svelte'
  import SystemStatusBar from '../components/SystemStatusBar.svelte'
  import WatchlistRow from '../components/WatchlistRow.svelte'
  import type { StatusResponse, Watchlist } from '../types'

  interface Props {
    status: StatusResponse | null
    watchlists: Watchlist[]
    onChanged: () => Promise<void>
  }

  let { status, watchlists, onChanged }: Props = $props()

  let strictMode = $derived(status?.reconcile_mode === 'strict')
  let defaultIntervalSecs = $derived(
    status?.polling.default_interval_secs ?? 1800,
  )

  let bannerError = $state<string | null>(null)
  let editingId = $state<number | null>(null)
</script>

<svelte:head>
  <title>Watchlists — blip</title>
</svelte:head>

{#if status}
  <SystemStatusBar {status} />
{/if}

{#if bannerError}
  <div class="mt-4 rounded-lg border border-danger bg-elevated px-3 py-2 text-sm text-danger">
    {bannerError}
  </div>
{/if}

{#if !strictMode}
  <AddWatchlistForm
    {defaultIntervalSecs}
    onCreated={onChanged}
    onError={(msg) => (bannerError = msg)}
  />
{/if}

<section class="mt-4 rounded-lg border border-border bg-elevated p-4">
  <h2 class="mt-0 mb-3 text-base font-semibold">
    Configured Watchlists ({watchlists.length})
  </h2>

  {#if watchlists.length === 0}
    <div class="px-3 py-6 text-center text-muted">
      No watchlists configured yet. Declare <code class="font-mono">watchlists:</code> in
      <code class="font-mono">blip.yaml</code> or add one above.
    </div>
  {:else}
    <div class="overflow-x-auto">
      <table class="w-full border-collapse text-sm">
        <thead>
          <tr class="border-b border-border text-left text-xs font-semibold text-muted">
            <th class="px-3 py-2">Watchlist</th>
            <th class="px-3 py-2">Feed URL</th>
            <th class="px-3 py-2">Cadence</th>
            <th class="px-3 py-2">Last Poll</th>
            <th class="px-3 py-2">Unread</th>
            <th class="px-3 py-2">Actions</th>
          </tr>
        </thead>
        <tbody>
          {#each watchlists as wl (wl.id)}
            <WatchlistRow
              watchlist={wl}
              {strictMode}
              {defaultIntervalSecs}
              editing={editingId === wl.id}
              onToggleEdit={() => (editingId = editingId === wl.id ? null : wl.id)}
              {onChanged}
              onError={(msg) => (bannerError = msg)}
            />
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>
