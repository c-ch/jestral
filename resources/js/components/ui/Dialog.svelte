<script lang="ts">
  import { cn } from "@/lib/cva.config";
  import type { HTMLDialogAttributes } from "svelte/elements";

  let { closedby = "any", class: className, children, ...rest }: HTMLDialogAttributes = $props();
</script>

<dialog {closedby} {...rest} class={cn("m-auto backdrop:bg-black/50", className)}>
  {@render children?.()}
</dialog>
