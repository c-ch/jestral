<script lang="ts">
  import { TriangleAlert, type LucideProps } from "@lucide/svelte";
  import type { Component, Snippet } from "svelte";

  let {
    icon: Icon = TriangleAlert,
    title,
    children,
  }: { icon?: Component<LucideProps>; title: string; children?: Snippet } = $props();
</script>

<div class="flex flex-col items-center gap-3 text-center">
  <Icon class="size-12 text-neutral-400" strokeWidth={1} absoluteStrokeWidth />
  <div class="flex flex-col gap-3">
    <h1 class="text-sm text-neutral-900">{title}</h1>
    {@render children?.()}
  </div>
</div>
