<script lang="ts">
  import { User } from "@lucide/svelte";
  import { cn } from "@/lib/cva.config";

  let { class: className }: { class?: string } = $props();
</script>

<div
  class={cn(
    "flex aspect-square items-center justify-center overflow-hidden rounded-full border border-neutral-200 bg-neutral-100",
    className,
  )}
>
  <User class="size-1/3 text-neutral-200" strokeWidth={1} />
</div>
