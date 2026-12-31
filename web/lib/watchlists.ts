export type PollOverrideResult =
  { ok: true; value: number | null } | { ok: false; error: string }

export function parsePollOverride(
  raw: string | number | null,
): PollOverrideResult {
  if (raw === null) return { ok: true, value: null }
  const text = String(raw).trim()
  if (text === '') return { ok: true, value: null }
  const n = Number(text)
  if (!Number.isInteger(n) || n < 30) {
    return {
      ok: false,
      error: 'Poll override must be an integer >= 30 seconds',
    }
  }
  return { ok: true, value: n }
}
