<script lang="ts">
  import { inertia } from "@inertiajs/svelte";
  import pauseIcon from "@/assets/pause.svg?raw";
  import playIcon from "@/assets/play.svg?raw";
  import PlaybackBars from "@/components/player/PlaybackBars.svelte";
  import CreditLinks from "@/components/release/CreditLinks.svelte";
  import ReleaseCover from "@/components/release/ReleaseCover.svelte";
  import { cn } from "@/lib/cva.config";
  import { creditOf, recordingTitle, type Recording, type Release } from "@/lib/library";
  import { formatTime } from "@/lib/time";

  type Props = {
    recording: Recording;
    release: Release;
    current: boolean;
    playing: boolean;
    onplay: () => void;
  };

  let { recording, release, current, playing, onplay }: Props = $props();

  const pausable = $derived(current && playing);
  const artist = $derived(creditOf(recording.credits, "artist"));

  function onRowClick(event: MouseEvent & { currentTarget: HTMLDivElement }) {
    if (event.target instanceof Element && event.target.closest("button, a")) return;
    // Don't start playback when the click ends a text selection.
    if (!window.getSelection()?.isCollapsed) return;
    event.currentTarget.querySelector("button")?.click();
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div
  class={cn(
    "group flex w-full items-center gap-3 py-2 pr-1 hover:bg-neutral-50",
    current && "bg-neutral-100 hover:bg-neutral-100",
  )}
  aria-current={current ? "true" : undefined}
  onclick={onRowClick}
>
  <button
    type="button"
    class="group/play relative shrink-0 rounded-md focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-neutral-900"
    aria-label="{pausable ? 'Pause' : 'Play'} {recordingTitle(recording)}"
    onclick={onplay}
  >
    <ReleaseCover {release} loading="eager" class="size-10" />
    <span
      class={cn(
        "absolute inset-0 flex items-center justify-center rounded-md bg-neutral-900/50 text-white",
        !current && "opacity-0 group-hover:opacity-100 group-focus-visible/play:opacity-100",
      )}
    >
      {#if current}
        <PlaybackBars {playing} class="group-hover:hidden group-focus-visible/play:hidden" />
      {/if}
      <span
        class={cn(
          "size-5 [&>svg]:size-full",
          current && "hidden group-hover:block group-focus-visible/play:block",
        )}
        aria-hidden="true"
      >
        {@html pausable ? pauseIcon : playIcon}
      </span>
    </span>
  </button>
  <div class="flex min-w-0 flex-1 flex-col items-start text-xs">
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
  {#if recording.duration_ms !== null}
    <span class="shrink-0 text-[0.625rem] text-neutral-500 tabular-nums">
      {formatTime(recording.duration_ms / 1000)}
    </span>
  {/if}
</div>
