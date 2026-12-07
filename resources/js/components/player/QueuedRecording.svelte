<script lang="ts">
  import { inertia } from "@inertiajs/svelte";
  import CreditLinks from "@/components/release/CreditLinks.svelte";
  import ReleaseCover from "@/components/release/ReleaseCover.svelte";
  import { cn } from "@/lib/cva.config";
  import { creditOf, recordingTitle } from "@/lib/library";
  import type { QueuedRecording } from "@/lib/player.svelte";

  let { recording, release, class: className }: QueuedRecording & { class?: string } = $props();

  const artist = $derived(creditOf(recording.credits, "artist"));
</script>

<div class={cn("flex h-14 min-w-0 shrink-0 items-center gap-2", className)}>
  <ReleaseCover {release} loading="lazy" class="size-10 shrink-0" />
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
</div>
