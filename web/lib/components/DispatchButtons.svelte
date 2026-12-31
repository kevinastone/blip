<script lang="ts">
  import type { TargetSummary } from '../types'

  export interface DispatchStatus {
    state: 'pending' | 'ok' | 'error'
    message?: string
  }

  interface Props {
    targets: TargetSummary[]
    states?: Record<string, DispatchStatus>
    onDispatch: (targetId: string) => void
  }

  let { targets, states = {}, onDispatch }: Props = $props()
</script>

{#each targets as t (t.id)}
  <button
    type="button"
    class="btn btn-sm btn-dispatch {states[t.id]?.state === 'ok'
      ? 'btn-ok'
      : states[t.id]?.state === 'error'
        ? 'btn-err'
        : ''}"
    disabled={states[t.id]?.state === 'pending'}
    onclick={() => onDispatch(t.id)}
    title={states[t.id]?.message ?? `Send to ${t.name}`}
  >
    {#if states[t.id]?.state === 'pending'}
      Sending…
    {:else if states[t.id]?.state === 'ok'}
      Sent ✓
    {:else if states[t.id]?.state === 'error'}
      Failed
    {:else}
      → {t.name}
    {/if}
  </button>
{/each}
