<script lang="ts">
  import { Disc3 } from "@lucide/svelte";
  import { releaseCoverUrl, type Release } from "@/lib/library";
  import { cn } from "@/lib/cva.config";

  let {
    release,
    loading,
    class: className,
  }: { release: Release; loading?: "eager" | "lazy"; class?: string } = $props();

  let coverFailed = $state(false);
</script>

<div
  class={cn(
    "aspect-square overflow-hidden rounded-md border border-neutral-200 bg-neutral-100",
    className,
  )}
>
  {#if coverFailed}
    <div class="flex size-full items-center justify-center">
      <Disc3 class="size-1/3 text-neutral-200" strokeWidth={1} />
    </div>
  {:else}
    <img
      src={releaseCoverUrl(release)}
      alt=""
      {loading}
      class="size-full object-cover"
      onerror={() => (coverFailed = true)}
    />
  {/if}
</div>
