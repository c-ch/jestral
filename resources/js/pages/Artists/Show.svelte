<script lang="ts">
  import ArtistImage from "@/components/artist/ArtistImage.svelte";
  import ReleaseCard from "@/components/release/ReleaseCard.svelte";
  import type { Artist, Discography } from "@/lib/library";

  type Props = { artist: Artist; discography: Discography };

  let { artist, discography }: Props = $props();

  const sections = $derived(
    (
      [
        { title: "Albums", releases: discography.albums, subtitle: "year" },
        { title: "EPs", releases: discography.eps, subtitle: "year" },
        { title: "Singles", releases: discography.singles, subtitle: "year" },
        { title: "Other", releases: discography.other, subtitle: "year" },
        { title: "Appears on", releases: discography.appears_on, subtitle: "artist" },
      ] as const
    ).filter(({ releases }) => releases.length > 0),
  );
</script>

<div class="flex flex-col gap-6 p-4">
  <header class="flex items-center gap-6">
    <ArtistImage class="w-48 shrink-0" />
    <h1 class="min-w-0 truncate text-2xl font-bold text-neutral-900">{artist.name}</h1>
  </header>

  <div class="flex flex-wrap gap-x-4 gap-y-6">
    {#each sections as { title, releases, subtitle } (title)}
      <section
        class="flex max-w-full basis-[calc(var(--count)*11rem-1rem)] flex-col gap-2"
        style:--count={releases.length}
      >
        <h2 class="text-xs font-medium tracking-wide text-neutral-400 uppercase">{title}</h2>
        <div class="grid grid-cols-[repeat(auto-fill,minmax(10rem,1fr))] gap-4">
          {#each releases as release (release.id)}
            <ReleaseCard {release} {subtitle} />
          {/each}
        </div>
      </section>
    {:else}
      <p class="text-sm text-neutral-500">No releases</p>
    {/each}
  </div>
</div>
