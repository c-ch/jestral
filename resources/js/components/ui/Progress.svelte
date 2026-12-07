<script lang="ts">
  import { cn } from "@/lib/cva.config";
  import type { HTMLProgressAttributes } from "svelte/elements";

  let { class: className, max = 100, ...rest }: HTMLProgressAttributes = $props();
</script>

<progress
  {max}
  class={cn(
    "block h-2 w-full appearance-none overflow-hidden rounded-full bg-neutral-200",
    "[&::-webkit-progress-bar]:bg-neutral-200",
    "[&::-webkit-progress-value]:rounded-none [&::-webkit-progress-value]:bg-neutral-900 [&::-webkit-progress-value]:transition-[width]",
    "[&::-moz-progress-bar]:rounded-none [&::-moz-progress-bar]:bg-neutral-900",
    className,
  )}
  {...rest}
></progress>
