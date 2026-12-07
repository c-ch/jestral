<script lang="ts">
  import { cn } from "@/lib/cva.config";
  import { player } from "@/lib/player.svelte";
  import nextIcon from "@/assets/next.svg?raw";
  import pauseIcon from "@/assets/pause.svg?raw";
  import playIcon from "@/assets/play.svg?raw";
  import previousIcon from "@/assets/previous.svg?raw";
  import repeatIcon from "@/assets/repeat.svg?raw";
  import shuffleIcon from "@/assets/shuffle.svg?raw";

  let { class: className }: { class?: string } = $props();

  const disabled = $derived(!player.current);
</script>

{#snippet control(
  label: string,
  svg: string,
  iconClass: string,
  onclick: () => void,
  pressed?: boolean,
)}
  <button
    type="button"
    aria-label={label}
    aria-pressed={pressed}
    {disabled}
    class={cn(
      "inline-flex size-8 items-center justify-center rounded-md text-neutral-900 hover:bg-neutral-100",
      pressed === false && "text-neutral-400",
      "disabled:text-neutral-300 disabled:hover:bg-transparent",
    )}
    {onclick}
  >
    <span class={cn("[&>svg]:size-full", iconClass)}>{@html svg}</span>
  </button>
{/snippet}

<div class={cn("flex items-center", className)}>
  {@render control("Shuffle", shuffleIcon, "size-5", () => player.toggleShuffle(), player.shuffle)}
  {@render control("Previous", previousIcon, "size-5", () => player.previous())}
  {@render control(
    player.paused ? "Play" : "Pause",
    player.paused ? playIcon : pauseIcon,
    "size-7",
    () => (player.paused ? player.play() : player.pause()),
  )}
  {@render control("Next", nextIcon, "size-5", () => player.next())}
  {@render control("Repeat", repeatIcon, "size-5", () => player.toggleRepeat(), player.repeat)}
</div>
