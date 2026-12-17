<script lang="ts">
  import { router } from "@inertiajs/svelte";
  import { onMount } from "svelte";
  import { cn } from "@/lib/cva.config";
  import type { HTMLDialogAttributes } from "svelte/elements";

  let { class: className, children, ...rest }: HTMLDialogAttributes = $props();

  let element: HTMLDialogElement;

  const close = () => element.close();
  export const toggle = () => (element.open ? close() : element.show());

  onMount(() => router.on("navigate", close));
</script>

<dialog
  bind:this={element}
  closedby="closerequest"
  {...rest}
  class={cn("absolute inset-0 isolate size-full bg-transparent", className)}
>
  {@render children?.()}
  <!-- Last, so that opening focuses the content instead. -->
  <button
    type="button"
    tabindex="-1"
    aria-label="Close"
    onclick={close}
    class="absolute inset-0 -z-10 cursor-default bg-white/60 backdrop-blur-sm"
  ></button>
</dialog>
