<script lang="ts">
  import { formatDefaultInterval } from '../format'
  import type { StatusResponse } from '../types'

  interface Props {
    status: StatusResponse
  }

  let { status }: Props = $props()

  let strictMode = $derived(status.reconcile_mode === 'strict')
</script>

<div
  class="mt-4 flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border bg-elevated px-3 py-2 text-sm text-muted"
>
  <div class="flex flex-wrap items-center gap-x-2 gap-y-1">
    <span>
      <strong class="text-ink">Reconcile Mode:</strong>
      <span class="font-mono text-xs">{status.reconcile_mode}</span>
    </span>
    <span>·</span>
    <span>
      <strong class="text-ink">Default Poll Interval:</strong>
      <span class="font-mono text-xs">
        {formatDefaultInterval(status.polling.default_interval_secs)}
      </span>
    </span>
    {#if status.retention.enabled}
      <span>·</span>
      <span>
        <strong class="text-ink">Retention Window:</strong>
        <span class="font-mono text-xs">
          {status.retention.max_entries_per_watchlist}/feed
        </span>
      </span>
    {/if}
    <span>·</span>
    <span>
      <strong class="text-ink">Backend:</strong>
      <span class="font-mono text-xs">{status.database_backend}</span>
    </span>
  </div>

  {#if strictMode}
    <span class="badge bg-warn/14 text-warn">GitOps Strict (Read-Only Watchlists)</span>
  {/if}
</div>
