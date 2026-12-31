<script lang="ts">
  import { onDestroy } from 'svelte'
  import { copyToClipboard } from '../format'
  import type { PayloadKind } from '../types'

  interface Props {
    url: string
    payloadKind?: PayloadKind
  }

  let { url, payloadKind }: Props = $props()

  let copied = $state(false)
  let timer: ReturnType<typeof setTimeout> | null = null

  onDestroy(() => {
    if (timer !== null) clearTimeout(timer)
  })

  async function handleClick(ev: MouseEvent) {
    if (ev.metaKey || ev.ctrlKey || ev.shiftKey || ev.altKey || ev.button !== 0) {
      return
    }
    ev.preventDefault()
    await copyToClipboard(url)
    copied = true
    if (timer !== null) clearTimeout(timer)
    timer = setTimeout(() => {
      copied = false
      timer = null
    }, 1500)
  }

  let title = $derived(
    payloadKind
      ? `Left-click to copy ${payloadKind.toUpperCase()} URL, or right-click as a link`
      : 'Left-click to copy URL, or right-click as a link',
  )
</script>

<a
  href={url}
  class="btn btn-sm {copied ? 'btn-ok' : ''}"
  onclick={handleClick}
  {title}
>
  {copied ? 'Copied ✓' : 'Copy Link'}
</a>
