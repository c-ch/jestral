<script lang="ts">
  import { X } from "@lucide/svelte";
  import QueuedRecording from "@/components/player/QueuedRecording.svelte";
  import Button from "@/components/ui/Button.svelte";
  import { cn } from "@/lib/cva.config";
  import { recordingTitle } from "@/lib/library";
  import { player } from "@/lib/player.svelte";

  let { id, class: className }: { id: string; class?: string } = $props();
</script>

<div
  {id}
  popover="auto"
  class={cn(
    "inset-auto bottom-14 left-0 m-0 h-160 w-(--queue-width) flex-col rounded-tr-md border-t border-r border-neutral-200 bg-white shadow-[0_0_16px_rgb(0_0_0/0.2)] [clip-path:inset(-2rem_-2rem_0_0)] open:flex",
    className,
  )}
>
  <header
    class="flex h-10 shrink-0 items-center justify-between border-b border-neutral-200 pr-2 pl-4"
  >
    <h2 class="text-xs font-medium text-neutral-900">Queue</h2>
    <Button
      variant="ghost"
      size="icon-xs"
      popovertarget={id}
      popovertargetaction="hide"
      class="text-neutral-500"
      aria-label="Close queue"
    >
      <X />
    </Button>
  </header>
  <div class="flex flex-1 flex-col-reverse overflow-y-auto">
    {#each player.upNext as entry (entry.key)}
      <div class="group flex items-center pr-2 hover:bg-neutral-50">
        <QueuedRecording recording={entry.recording} release={entry.release} class="flex-1 pl-4" />
        <Button
          variant="ghost"
          size="icon-xs"
          class="text-neutral-500 opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
          aria-label="Remove {recordingTitle(entry.recording)} from queue"
          onclick={() => player.remove(entry.key)}
        >
          <X />
        </Button>
      </div>
    {:else}
      <p class="p-4 text-xs text-neutral-500">Nothing up next</p>
    {/each}
  </div>
</div>
