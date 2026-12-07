<script lang="ts">
  import { cn } from "@/lib/cva.config";
  import type { HTMLAttributes } from "svelte/elements";

  let {
    popover = "auto",
    class: className,
    children,
    ...rest
  }: HTMLAttributes<HTMLDivElement> = $props();
</script>

<div
  {popover}
  {...rest}
  class={cn(
    "inset-auto m-0 [position-area:bottom_span-right] [position-try-fallbacks:flip-block,flip-inline]",
    className,
  )}
>
  {@render children?.()}
</div>
