import { loadEntriesPage } from '#lib/entries-load.ts'
import type { PageLoad } from './$types'

export const load: PageLoad = (event) =>
  loadEntriesPage(
    event,
    { kind: 'watchlist', id: event.params.id },
    event.params.view,
  )
