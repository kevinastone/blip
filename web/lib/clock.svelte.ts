export class Clock {
  now = $state(Date.now())

  tick(): void {
    this.now = Date.now()
  }

  start(intervalMs = 60_000): () => void {
    this.tick()

    const onInterval = () => {
      if (
        typeof document !== 'undefined' &&
        document.visibilityState === 'hidden'
      ) {
        return
      }
      this.tick()
    }

    const onVisibilityChange = () => {
      if (document.visibilityState === 'visible') {
        this.tick()
      }
    }

    const timer = setInterval(onInterval, intervalMs)
    if (typeof document !== 'undefined') {
      document.addEventListener('visibilitychange', onVisibilityChange)
    }

    return () => {
      clearInterval(timer)
      if (typeof document !== 'undefined') {
        document.removeEventListener('visibilitychange', onVisibilityChange)
      }
    }
  }
}

export const clock = new Clock()
