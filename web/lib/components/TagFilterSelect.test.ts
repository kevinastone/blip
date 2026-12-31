import { fireEvent, render, screen } from '@testing-library/svelte'
import { describe, expect, it, vi } from 'vitest'
import TagFilterSelect from './TagFilterSelect.svelte'

describe('TagFilterSelect', () => {
  it('renders tag options and emits selected tag or empty string when cleared', async () => {
    const onChange = vi.fn()
    render(TagFilterSelect, {
      props: {
        tags: ['linux', 'movies'],
        value: '',
        onChange,
      },
    })

    const select = screen.getByLabelText('Filter by tag')
    await fireEvent.change(select, { target: { value: 'movies' } })
    expect(onChange).toHaveBeenCalledWith('movies')

    await fireEvent.change(select, { target: { value: '' } })
    expect(onChange).toHaveBeenCalledWith('')
  })

  it('renders nothing when no tags exist', () => {
    render(TagFilterSelect, {
      props: {
        tags: [],
        value: '',
        onChange: vi.fn(),
      },
    })

    expect(screen.queryByLabelText('Filter by tag')).not.toBeInTheDocument()
  })
})
