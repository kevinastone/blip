import { loadEntryDetail } from '#lib/entries-load.ts'
import type { PageLoad } from './$types'

export const load: PageLoad = (event) => loadEntryDetail(event, event.params.id)
