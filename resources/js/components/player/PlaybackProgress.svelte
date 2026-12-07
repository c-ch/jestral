<script lang="ts">
  import { cn } from "@/lib/cva.config";
  import { formatTime } from "@/lib/time";
  import type { HTMLInputAttributes } from "svelte/elements";

  let {
    class: className,
    value = $bindable(0),
    min = 0,
    max = 100,
    ...rest
  }: HTMLInputAttributes = $props();

  const percent = (v: number) =>
    Number(max) > Number(min) ? ((v - Number(min)) / (Number(max) - Number(min))) * 100 : 0;

  let wrapper: HTMLDivElement;
  let hover = $state(0);

  function onpointermove(e: PointerEvent & { currentTarget: HTMLInputElement }) {
    const { left, width } = wrapper.getBoundingClientRect();
    const lo = Number(min);
    const hi = Number(max);
    const ratio = width > 0 ? Math.min(Math.max((e.clientX - left) / width, 0), 1) : 0;
    hover = lo + ratio * (hi - lo);
  }
</script>

<div
  bind:this={wrapper}
  style:--hover="{percent(hover)}%"
  data-time={formatTime(hover)}
  class={cn(
    "relative flex w-full items-center has-disabled:pointer-events-none",
    "after:pointer-events-none after:absolute after:left-[min(var(--hover),100%-(--spacing(0.5)))] after:hidden after:h-3 after:w-0.5 after:rounded-full after:bg-neutral-400 hover:after:block",
    "before:pointer-events-none before:absolute before:bottom-[calc(50%+(--spacing(2.5)))] before:left-(--hover) before:hidden before:-translate-x-1/2 before:text-[0.625rem] before:content-[attr(data-time)] hover:before:block",
    className,
  )}
>
  <div class="h-1.5 w-full overflow-hidden rounded-full bg-neutral-200">
    <div class="h-full bg-neutral-900" style:width="{percent(value)}%"></div>
  </div>
  <!-- A thumb twice as wide as the overhang makes the overhang map to min/max. -->
  <input
    type="range"
    bind:value
    {min}
    {max}
    {onpointermove}
    class={cn(
      "absolute -inset-x-2 inset-y-0 cursor-pointer appearance-none opacity-0 disabled:cursor-default",
      "[&::-webkit-slider-thumb]:w-4 [&::-webkit-slider-thumb]:appearance-none",
      "[&::-moz-range-thumb]:w-4 [&::-moz-range-thumb]:border-0",
    )}
    {...rest}
  />
</div>
