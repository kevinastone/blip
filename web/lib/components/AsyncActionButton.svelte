<script lang="ts">
  import { onDestroy } from 'svelte'

  interface Props {
    action: () => Promise<unknown>
    idleLabel: string
    pendingLabel?: string
    okLabel?: string
    errorLabel?: string
    title?: string
    class?: string
    onSuccess?: () => void | Promise<void>
  }

  let {
    action,
    idleLabel,
    pendingLabel = '…',
    okLabel = 'Done ✓',
    errorLabel = 'Failed',
    title,
    class: className = 'btn btn-sm',
    onSuccess,
  }: Props = $props()

  let status = $state<'idle' | 'pending' | 'ok' | 'error'>('idle')
  let timer: ReturnType<typeof setTimeout> | null = null

  onDestroy(() => {
    if (timer !== null) clearTimeout(timer)
  })

  function scheduleReset(delayMs: number) {
    if (timer !== null) clearTimeout(timer)
    timer = setTimeout(() => {
      status = 'idle'
      timer = null
    }, delayMs)
  }

  async function handleClick() {
    if (status === 'pending') return
    if (timer !== null) {
      clearTimeout(timer)
      timer = null
    }
    status = 'pending'
    try {
      await action()
      status = 'ok'
      await onSuccess?.()
      scheduleReset(2000)
    } catch {
      status = 'error'
      scheduleReset(2500)
    }
  }

  let label = $derived(
    {
      idle: idleLabel,
      pending: pendingLabel,
      ok: okLabel,
      error: errorLabel,
    }[status],
  )

  let statusClass = $derived(
    status === 'ok' ? 'btn-ok' : status === 'error' ? 'btn-err' : '',
  )
</script>

<button
  type="button"
  class="{className} {statusClass}"
  disabled={status === 'pending'}
  onclick={handleClick}
  {title}
>
  {label}
</button>
