import { loadEntriesPage } from '#lib/entries-load.ts'
import type { PageLoad } from './$types'

export const load: PageLoad = (event) =>
  loadEntriesPage(
    event,
    { kind: 'tag', tag: event.params.tag },
    event.params.view,
  )
