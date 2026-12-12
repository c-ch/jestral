<script lang="ts">
  import { creditOf, recordingTitle, type Recording } from "@/lib/library";
  import pauseIcon from "@/assets/pause.svg?raw";
  import playIcon from "@/assets/play.svg?raw";
  import PlaybackBars from "@/components/player/PlaybackBars.svelte";
  import CreditLinks from "@/components/release/CreditLinks.svelte";
  import { cn } from "@/lib/cva.config";
  import { formatTime } from "@/lib/time";

  type Props = {
    recordings: Array<Recording>;
    currentId?: string | null;
    playing?: boolean;
    onplay?: (recording: Recording) => void;
  };

  let { recordings, currentId = null, playing = false, onplay }: Props = $props();

  function onRowClick(event: MouseEvent & { currentTarget: HTMLTableRowElement }) {
    if (event.target instanceof Element && event.target.closest("button, a")) return;
    // Don't start playback when the click ends a text selection.
    if (!window.getSelection()?.isCollapsed) return;
    event.currentTarget.querySelector("button")?.click();
  }
</script>

<table class="w-full table-fixed border-b border-neutral-200 text-xs">
  <thead>
    <tr class="text-left font-medium tracking-wide text-neutral-400 uppercase">
      <th class="w-12 px-2 py-2"></th>
      <th class="px-2 py-2 font-medium">Title</th>
      <th class="px-2 py-2 font-medium">Artist</th>
      <th class="w-20 px-2 py-2 text-right font-medium">Length</th>
    </tr>
  </thead>
  <tbody>
    {#each recordings as recording (recording.id)}
      {@const current = recording.id === currentId}
      {@const pausable = current && playing}
      {@const artist = creditOf(recording.credits, "artist")}
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
      <tr
        class={cn(
          "group border-t border-neutral-200 hover:bg-neutral-50",
          current && "bg-neutral-100 hover:bg-neutral-100",
        )}
        aria-current={current ? "true" : undefined}
        onclick={onRowClick}
      >
        <td class="px-2 py-3 text-neutral-500 tabular-nums">
          <button
            type="button"
            class="group/play block focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-neutral-900"
            aria-label="{pausable ? 'Pause' : 'Play'} {recordingTitle(recording)}"
            onclick={() => onplay?.(recording)}
          >
            {#if current}
              <PlaybackBars
                {playing}
                class="-m-0.5 text-neutral-500/60 group-hover:hidden group-focus-visible/play:hidden"
              />
            {:else}
              <span class="group-hover:hidden group-focus-visible/play:hidden">
                {recording.position ?? ""}
              </span>
            {/if}
            <span
              class="-m-0.5 hidden size-5 text-neutral-500/60 group-hover:block group-focus-visible/play:block [&>svg]:size-full"
              aria-hidden="true"
            >
              {@html pausable ? pauseIcon : playIcon}
            </span>
          </button>
        </td>
        <td class="truncate px-2 py-3 text-neutral-900">{recordingTitle(recording)}</td>
        <td class="truncate px-2 py-3 text-neutral-500">
          <CreditLinks credit={artist} />
        </td>
        <td class="px-2 py-3 text-right text-neutral-500 tabular-nums">
          {recording.duration_ms === null ? "" : formatTime(recording.duration_ms / 1000)}
        </td>
      </tr>
    {/each}
  </tbody>
</table>
