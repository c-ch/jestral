<script lang="ts">
  import { cn } from "@/lib/cva.config";
  import type { HTMLInputAttributes } from "svelte/elements";

  let { value = $bindable(), ...rest }: HTMLInputAttributes = $props();
</script>

<!-- class must come after the spread so it overrides rest.class -->
<input
  bind:value
  {...rest}
  class={cn(
    "h-9 w-full min-w-0 rounded-md border border-neutral-200 bg-transparent px-3 py-1 text-base text-neutral-900 transition-[color,box-shadow] outline-none selection:bg-neutral-900 selection:text-neutral-50 file:inline-flex file:h-7 file:border-0 file:bg-transparent file:text-sm file:font-medium file:text-neutral-900 placeholder:text-neutral-500 disabled:pointer-events-none disabled:cursor-not-allowed disabled:opacity-50 md:text-sm dark:border-white/15 dark:bg-white/5 dark:text-neutral-50",
    "focus-visible:border-neutral-400 focus-visible:ring-3 focus-visible:ring-neutral-400/50",
    "aria-invalid:border-red-600 aria-invalid:ring-red-600/20 dark:aria-invalid:ring-red-600/40",
    rest.class,
  )}
/>
