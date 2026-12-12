<script lang="ts">
  import ReleaseCover from "@/components/release/ReleaseCover.svelte";
  import CreditLinks from "@/components/release/CreditLinks.svelte";
  import ReleaseTracklist from "@/components/release/ReleaseTracklist.svelte";
  import { creditOf, releaseTitle, type Medium, type Recording, type Release } from "@/lib/library";
  import { player } from "@/lib/player.svelte";

  type Props = { release: Release; recordings: Array<Recording> };

  let { release, recordings }: Props = $props();

  const albumArtist = $derived(creditOf(release.credits, "albumartist"));

  const meta = $derived([release.genres[0], release.date?.slice(0, 4)].filter(Boolean).join(" · "));

  function play(recording: Recording) {
    if (recording.id === player.current?.recording.id) {
      if (player.paused) player.play();
      else player.pause();
      return;
    }
    player.playRecordings(
      recordings.map((recording) => ({ recording, release })),
      recordings.indexOf(recording),
    );
  }

  const onMedium = $derived(
    Map.groupBy(recordings, (recording: Recording) => recording.medium_position),
  );
  const showHeaders = $derived(
    release.mediums.length > 1 || release.mediums.some((medium) => medium.title),
  );

  const header = ({ position, format, title }: Medium) =>
    [`${format ?? "Medium"} ${position}`, title].filter(Boolean).join(" · ");
</script>

<div class="flex flex-col gap-6 p-4">
  <header class="flex items-start gap-6">
    <ReleaseCover {release} class="w-64 shrink-0" />
    <div class="flex min-w-0 flex-col pt-2">
      <h1 class="truncate text-2xl font-bold text-neutral-900">
        {releaseTitle(release)}
      </h1>
      <p class="truncate text-lg text-neutral-500">
        <CreditLinks credit={albumArtist} />
      </p>
      {#if meta}
        <p class="mt-1 text-xs font-medium text-neutral-500">{meta}</p>
      {/if}
    </div>
  </header>

  <div class="flex flex-col gap-6">
    {#each release.mediums as medium (medium.position)}
      <section>
        {#if showHeaders}
          <h2 class="px-2 pb-2 text-xs font-medium text-neutral-500">
            {header(medium)}
          </h2>
        {/if}
        <ReleaseTracklist
          recordings={onMedium.get(medium.position) ?? []}
          currentId={player.current?.recording.id}
          playing={!player.paused}
          onplay={play}
        />
      </section>
    {/each}
  </div>
</div>
