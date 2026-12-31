<script lang="ts">
  import { onMount, type Snippet } from 'svelte'
  import Topbar from '#lib/components/Topbar.svelte'
  import { activeNavFor } from '#lib/routes.ts'
  import { shell } from '#lib/shell.svelte.ts'
  import { page } from '$app/state'
  import '../styles/app.css'

  interface Props {
    children: Snippet
  }

  let { children }: Props = $props()

  let showKbd = $state(false)

  onMount(() => {
    void shell.load()
    return shell.subscribeToEvents()
  })

  let activeNav = $derived(activeNavFor(page.route.id, page.params))

  function handleGlobalKeydown(ev: KeyboardEvent) {
    const tag = (ev.target as HTMLElement | null)?.tagName ?? ''
    if (
      tag === 'INPUT' ||
      tag === 'SELECT' ||
      tag === 'TEXTAREA' ||
      ev.metaKey ||
      ev.ctrlKey ||
      ev.altKey
    ) {
      return
    }
    if (ev.key === '?') {
      showKbd = !showKbd
    }
  }
</script>

<svelte:window onkeydown={handleGlobalKeydown} />

<Topbar
  {activeNav}
  counts={shell.counts}
  {showKbd}
  onToggleKbd={() => (showKbd = !showKbd)}
  onRefreshed={() => shell.triggerRefresh()}
/>

<main class="mx-auto max-w-7xl px-4 pb-12">
  {@render children()}
</main>
