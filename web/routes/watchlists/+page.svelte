<script lang="ts">
  import { shell } from '#lib/shell.svelte.ts'
  import WatchlistsView from '#lib/views/WatchlistsView.svelte'
</script>

<WatchlistsView
  status={shell.status}
  watchlists={shell.watchlists}
  onChanged={() => shell.reloadWatchlistsAndStatus()}
/>
