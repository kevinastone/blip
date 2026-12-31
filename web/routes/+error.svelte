<script lang="ts">
  import { routes } from '#lib/routes.ts'
  import { page } from '$app/state'
</script>

<svelte:head>
  <title>{page.status} — blip</title>
</svelte:head>

<div class="mt-8 rounded-lg border border-border bg-elevated px-6 py-12 text-center">
  <p class="m-0 font-mono text-sm font-semibold text-muted">{page.status}</p>
  <h1 class="mt-2 mb-2 text-lg font-semibold text-ink">
    {page.status === 404 ? 'Page not found' : 'Something went wrong'}
  </h1>
  {#if page.error?.message}
    <p class="m-0 mb-5 text-sm text-muted">{page.error.message}</p>
  {/if}
  <div class="flex flex-wrap items-center justify-center gap-2">
    <a href={routes.entries({ view: 'unread' })} class="btn btn-primary">
      ← Back to Unread
    </a>
    <a href={routes.watchlists()} class="btn">Watchlists</a>
  </div>
</div>
