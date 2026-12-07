<script lang="ts">
  import { inertia } from "@inertiajs/svelte";
  import type { Snippet } from "svelte";
  import queueIcon from "@/assets/queue.svg?raw";
  import PlayQueue from "@/components/player/PlayQueue.svelte";
  import PlaybackControls from "@/components/player/PlaybackControls.svelte";
  import PlaybackProgress from "@/components/player/PlaybackProgress.svelte";
  import CreditLinks from "@/components/release/CreditLinks.svelte";
  import ReleaseCover from "@/components/release/ReleaseCover.svelte";
  import { creditOf, recordingTitle } from "@/lib/library";
  import { player } from "@/lib/player.svelte";
  import { formatTime } from "@/lib/time";

  let { children }: { children?: Snippet } = $props();

  let dragged = $state<number>();

  const position = $derived(dragged ?? player.currentTime);
</script>

<footer
  class="grid h-14 shrink-0 grid-cols-[1fr_auto_1fr] gap-3 border-t border-neutral-200 px-4 [--queue-width:--spacing(96)]"
>
  <div class="flex max-w-[calc(var(--queue-width)-2rem)] min-w-0 items-center gap-2">
    {#if player.current}
      {@const { recording, release } = player.current}
      {@const artist = creditOf(recording.credits, "artist")}
      <button
        type="button"
        popovertarget="play-queue"
        class="group relative shrink-0 rounded-md outline-hidden"
        aria-label="Play queue"
      >
        <ReleaseCover {release} class="size-10" />
        <div
          class="absolute inset-0 flex items-center justify-center rounded-md bg-neutral-900/50 text-white opacity-0 group-hover:opacity-100 group-focus-visible:opacity-100"
        >
          <span class="size-5 [&>svg]:size-full">{@html queueIcon}</span>
        </div>
      </button>
      <div class="flex min-w-0 flex-col items-start text-xs">
        <a
          href="/releases/{release.id}"
          use:inertia={{ prefetch: true }}
          class="max-w-full truncate text-neutral-900 link"
          title={recording.title ?? undefined}
        >
          {recordingTitle(recording)}
        </a>
        <span class="max-w-full truncate text-neutral-500" title={artist?.name}>
          <CreditLinks credit={artist} />
        </span>
      </div>
      <PlayQueue id="play-queue" />
    {/if}
  </div>
  <div class="flex items-center gap-2 text-[0.625rem] text-neutral-500 tabular-nums">
    <PlaybackControls class="mr-2" />
    <span>{formatTime(position)}</span>
    <PlaybackProgress
      value={position}
      max={player.duration}
      disabled={!player.current}
      oninput={(event) => (dragged = event.currentTarget.valueAsNumber)}
      onchange={(event) => {
        player.seek(event.currentTarget.valueAsNumber);
        dragged = undefined;
      }}
      class="w-64 self-stretch"
    />
    <span>{formatTime(player.duration)}</span>
  </div>
  <div class="flex min-w-0 items-center justify-end">
    {@render children?.()}
  </div>
</footer>
