<script lang="ts">
  import playbackBarsIcon from "@/assets/playback-bars.svg?raw";
  import { cn } from "@/lib/cva.config";

  let { playing, class: className }: { playing: boolean; class?: string } = $props();
</script>

<span
  class={cn(
    "block size-4 [&>svg]:size-full",
    "[&_rect]:origin-bottom [&_rect]:animate-playback-bar motion-reduce:[&_rect]:animate-none",
    !playing && "[&_rect]:[animation-play-state:paused]",
    className,
  )}
>
  {@html playbackBarsIcon}
</span>
<span class="sr-only">{playing ? "Now playing" : "Paused"}</span>
