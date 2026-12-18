<script module lang="ts">
  import { SvelteSet } from "svelte/reactivity";

  const failedCoverUrls = new SvelteSet<string>();
</script>

<script lang="ts">
  import { Disc3 } from "@lucide/svelte";
  import { releaseCoverUrl, type Release } from "@/lib/library";
  import { cn } from "@/lib/cva.config";

  let {
    release,
    loading,
    fetchpriority,
    class: className,
  }: {
    release: Release;
    loading?: "eager" | "lazy";
    fetchpriority?: "high" | "low" | "auto";
    class?: string;
  } = $props();

  const src = $derived.by(() => {
    const url = releaseCoverUrl(release);
    return url && !failedCoverUrls.has(url) ? url : null;
  });
</script>

<div
  class={cn(
    "aspect-square overflow-hidden rounded-md border border-neutral-200 bg-neutral-100",
    className,
  )}
>
  {#if src}
    <img
      {src}
      alt=""
      {loading}
      {fetchpriority}
      decoding="async"
      class="size-full object-cover"
      onerror={() => failedCoverUrls.add(src)}
    />
  {:else}
    <div class="flex size-full items-center justify-center">
      <Disc3 class="size-1/3 text-neutral-200" strokeWidth={1} />
    </div>
  {/if}
</div>
