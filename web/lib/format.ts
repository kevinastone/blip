import type { Entry, PayloadKind, TargetSummary, Watchlist } from './types'

const localTimeFmt =
  typeof Intl !== 'undefined' && Intl.DateTimeFormat
    ? new Intl.DateTimeFormat(undefined, {
        year: 'numeric',
        month: 'short',
        day: 'numeric',
        hour: 'numeric',
        minute: '2-digit',
        timeZoneName: 'short',
      })
    : null

const pluralRules =
  typeof Intl !== 'undefined' && Intl.PluralRules
    ? new Intl.PluralRules('en')
    : null

export function pluralize(
  count: number,
  singular: string,
  plural = `${singular}s`,
): string {
  const isOne = pluralRules ? pluralRules.select(count) === 'one' : count === 1
  return isOne ? singular : plural
}

export function formatLocalDateTime(iso: string): string {
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return iso
  return localTimeFmt ? localTimeFmt.format(d) : d.toUTCString()
}

export function formatRelativeTime(
  iso: string,
  nowMs: number = Date.now(),
): string {
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return ''
  const secs = Math.floor((nowMs - d.getTime()) / 1000)
  if (secs < 0) return 'just now'
  if (secs < 60) return `${secs}s ago`
  if (secs < 3600) return `${Math.floor(secs / 60)}m ago`
  if (secs < 86400) return `${Math.floor(secs / 3600)}h ago`
  return `${Math.floor(secs / 86400)}d ago`
}

export function formatSize(bytes: number | null): string | null {
  if (!bytes || bytes <= 0) return null
  const KIB = 1024
  const MIB = KIB * 1024
  const GIB = MIB * 1024
  const TIB = GIB * 1024
  if (bytes >= TIB) return `${(bytes / TIB).toFixed(2)} TiB`
  if (bytes >= GIB) return `${(bytes / GIB).toFixed(2)} GiB`
  if (bytes >= MIB) return `${(bytes / MIB).toFixed(1)} MiB`
  if (bytes >= KIB) return `${(bytes / KIB).toFixed(0)} KiB`
  return `${bytes} B`
}

export function formatSwarm(
  seeders: number | null,
  peers: number | null,
): string | null {
  if (seeders !== null && peers !== null) return `S:${seeders} / P:${peers}`
  if (seeders !== null) return `S:${seeders}`
  if (peers !== null) return `P:${peers}`
  return null
}

export function formatIntervalSecs(secs: number): string {
  if (secs % 3600 === 0) return `${secs / 3600}h`
  if (secs % 60 === 0) return `${secs / 60}m`
  return `${secs}s`
}

export function formatDefaultInterval(secs: number): string {
  const short = formatIntervalSecs(secs)
  return secs % 60 === 0 ? `${short} (${secs}s)` : short
}

export function watchlistIntervalLabel(wl: Watchlist): string {
  const base = formatIntervalSecs(wl.effective_poll_interval_secs)
  return wl.poll_interval_secs === null ? `${base} (default)` : base
}

export function openLabel(kind: PayloadKind): string {
  switch (kind) {
    case 'magnet':
      return 'Magnet'
    case 'nzb':
      return 'NZB'
    case 'torrent':
      return 'Torrent'
    default:
      return 'Open'
  }
}

export function payloadBadgeClasses(kind: PayloadKind): string {
  switch (kind) {
    case 'magnet':
      return 'bg-magnet-bg text-magnet-fg'
    case 'nzb':
      return 'bg-nzb-bg text-nzb-fg'
    case 'torrent':
      return 'bg-torrent-bg text-torrent-fg'
    default:
      return 'bg-hover text-muted border-border'
  }
}

export function matchingTargets(
  targets: TargetSummary[],
  entry: Entry,
): TargetSummary[] {
  if (!entry.download_url && !entry.entry_url) return []
  return targets.filter((t) => {
    if (!t.enabled) return false
    if (!t.payload_kinds.includes(entry.payload_kind)) return false
    if (t.watchlist_tags.length > 0) {
      const tag = entry.watchlist.tag
      if (!tag) return false
      if (
        !t.watchlist_tags.some((wt) => wt.toLowerCase() === tag.toLowerCase())
      ) {
        return false
      }
    }
    return true
  })
}

export async function copyToClipboard(text: string): Promise<void> {
  if (navigator.clipboard && window.isSecureContext) {
    await navigator.clipboard.writeText(text)
    return
  }
  const ta = document.createElement('textarea')
  ta.value = text
  ta.className = 'sr-only'
  document.body.appendChild(ta)
  ta.focus()
  ta.select()
  try {
    document.execCommand('copy')
  } finally {
    document.body.removeChild(ta)
  }
}
