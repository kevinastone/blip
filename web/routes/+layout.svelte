<script lang="ts">
  import { onMount, type Snippet } from 'svelte'
  import Topbar from '#lib/components/Topbar.svelte'
  import { isTypingTarget } from '#lib/keyboard.ts'
  import { activeNavFor, isEntriesRouteId } from '#lib/routes.ts'
  import { shell } from '#lib/shell.svelte.ts'
  import { afterNavigate } from '$app/navigation'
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

  afterNavigate(({ to }) => {
    if (to && isEntriesRouteId(to.route.id)) {
      shell.recordEntriesHref(`${to.url.pathname}${to.url.search}`)
    }
  })

  let activeNav = $derived(activeNavFor(page.route.id, page.params))

  function handleGlobalKeydown(ev: KeyboardEvent) {
    if (isTypingTarget(ev)) return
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
