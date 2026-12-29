<script lang="ts">
  import { api } from '../api'
  import type { EntryCounts } from '../types'

  interface Props {
    activeNav: 'unread' | 'starred' | 'all' | 'watchlists'
    counts: EntryCounts
    showKbd: boolean
    onToggleKbd: () => void
    onRefreshed?: () => void | Promise<void>
  }

  let { activeNav, counts, showKbd, onToggleKbd, onRefreshed }: Props = $props()

  let refreshState = $state<'idle' | 'pending' | 'queued' | 'error'>('idle')

  async function handleRefreshAll() {
    if (refreshState === 'pending') return
    refreshState = 'pending'
    try {
      await api.refreshAllWatchlists()
      refreshState = 'queued'
      onRefreshed?.()
      setTimeout(() => {
        refreshState = 'idle'
      }, 2000)
    } catch {
      refreshState = 'error'
      setTimeout(() => {
        refreshState = 'idle'
      }, 2500)
    }
  }

  const navLinkBase =
    'inline-flex items-center gap-1.5 rounded-md px-2.5 py-1.25 font-medium transition-colors'
</script>

<header class="sticky top-0 z-20 border-b border-border bg-elevated">
  <div class="mx-auto flex max-w-7xl flex-wrap items-center justify-between gap-3 px-4 py-2.5">
    <nav class="flex flex-wrap items-center gap-1.5" aria-label="Main navigation">
      <a
        href="/"
        class="mr-3 inline-flex items-center gap-1.5 font-mono text-[16px] font-bold tracking-tight text-ink"
      >
        <span class="inline-block size-2 rounded-full bg-success"></span>
        blip
      </a>

      <a
        href="/?status=unread"
        class="{navLinkBase} {activeNav === 'unread'
          ? 'bg-active text-ink'
          : 'text-muted hover:bg-hover hover:text-ink'}"
      >
        Unread
        <span class="rounded-full bg-border px-1.5 py-px font-mono text-[11px] text-ink">
          {counts.unread}
        </span>
      </a>

      <a
        href="/?status=all&starred=true"
        class="{navLinkBase} {activeNav === 'starred'
          ? 'bg-active text-ink'
          : 'text-muted hover:bg-hover hover:text-ink'}"
      >
        Starred
        <span class="rounded-full bg-border px-1.5 py-px font-mono text-[11px] text-ink">
          {counts.starred}
        </span>
      </a>

      <a
        href="/?status=all"
        class="{navLinkBase} {activeNav === 'all'
          ? 'bg-active text-ink'
          : 'text-muted hover:bg-hover hover:text-ink'}"
      >
        All
      </a>

      <a
        href="/watchlists"
        class="{navLinkBase} {activeNav === 'watchlists'
          ? 'bg-active text-ink'
          : 'text-muted hover:bg-hover hover:text-ink'}"
      >
        Watchlists
      </a>
    </nav>

    <div class="flex flex-wrap items-center gap-1.5">
      <button
        type="button"
        class="btn btn-sm {refreshState === 'queued'
          ? 'btn-ok'
          : refreshState === 'error'
            ? 'btn-err'
            : ''}"
        disabled={refreshState === 'pending'}
        onclick={handleRefreshAll}
        title="Queue immediate poll for all enabled feeds"
      >
        {#if refreshState === 'pending'}
          Polling…
        {:else if refreshState === 'queued'}
          Queued ✓
        {:else if refreshState === 'error'}
          Failed
        {:else}
          ↻ Refresh
        {/if}
      </button>

      <button
        type="button"
        class="btn btn-sm {showKbd ? 'border-accent text-accent' : ''}"
        onclick={onToggleKbd}
        title="Keyboard shortcuts"
        aria-expanded={showKbd}
      >
        ?
      </button>
    </div>
  </div>
</header>

{#if showKbd}
  <div class="mx-auto max-w-7xl px-4">
    <div
      class="mt-2.5 flex flex-wrap gap-4 rounded-lg border border-border bg-elevated px-3 py-2.5 text-[12.5px] text-muted"
    >
      <span><kbd>j</kbd> / <kbd>k</kbd> Next / Prev row</span>
      <span><kbd>Enter</kbd> / <kbd>o</kbd> View entry</span>
      <span><kbd>v</kbd> Open original article</span>
      <span><kbd>d</kbd> Send to downloader</span>
      <span><kbd>c</kbd> Copy download link</span>
      <span><kbd>m</kbd> Toggle read</span>
      <span><kbd>s</kbd> Toggle star</span>
      <span><kbd>?</kbd> Hide help</span>
    </div>
  </div>
{/if}
