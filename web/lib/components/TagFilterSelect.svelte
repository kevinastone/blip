<script lang="ts">
  interface Props {
    tags: string[]
    value: string
    onChange: (tag: string) => void
  }

  let { tags, value, onChange }: Props = $props()
</script>

{#if tags.length > 0}
  <select
    class="input-ctrl"
    aria-label="Filter by tag"
    {value}
    onchange={(ev) => onChange(ev.currentTarget.value)}
  >
    <option value="">All tags</option>
    {#each tags as t (t)}
      <option value={t}>{t}</option>
    {/each}
  </select>
{/if}
