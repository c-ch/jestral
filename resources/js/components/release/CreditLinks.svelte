<script lang="ts">
  import { inertia } from "@inertiajs/svelte";
  import { type Credit, creditParts } from "@/lib/library";

  let { credit, fallback }: { credit: Credit | undefined; fallback?: string } = $props();

  const parts = $derived(creditParts(credit, fallback));
</script>

{#each parts as { text, artist }, index (index)}
  {#if artist}
    <a href="/artists/{artist.id}" use:inertia={{ prefetch: true }} class="link">{text}</a>
  {:else}
    {text}
  {/if}
{/each}
