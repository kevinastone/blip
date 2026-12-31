import { api } from './api'
import { parseEntriesQuery } from './routes'
import type { EntriesQuery, Entry, EntryListPage, EntryScope } from './types'

export const ENTRIES_DEP = 'blip:entries'
export const ENTRY_DEP = 'blip:entry'

export interface EntriesLoadResult {
  query: EntriesQuery
  page: EntryListPage | null
  error: string | null
}

export interface EntryDetailLoadResult {
  entry: Entry | null
  error: string | null
}

interface LoadContext {
  url: URL
  fetch: typeof fetch
  depends: (...deps: `${string}:${string}`[]) => void
}

export async function loadEntriesPage(
  { url, fetch, depends }: LoadContext,
  scope: EntryScope,
  routeView?: 'all' | 'starred',
): Promise<EntriesLoadResult> {
  depends(ENTRIES_DEP)
  const query = parseEntriesQuery(url.searchParams, scope, routeView)
  try {
    const page = await api.listEntries(query, fetch)
    return { query, page, error: null }
  } catch (err) {
    return {
      query,
      page: null,
      error: err instanceof Error ? err.message : 'Failed to load entries',
    }
  }
}

export async function loadEntryDetail(
  { fetch, depends }: Pick<LoadContext, 'fetch' | 'depends'>,
  id: number,
): Promise<EntryDetailLoadResult> {
  depends(ENTRY_DEP)
  try {
    const entry = await api.getEntry(id, fetch)
    return { entry, error: null }
  } catch (err) {
    return {
      entry: null,
      error: err instanceof Error ? err.message : 'Failed to load entry',
    }
  }
}
