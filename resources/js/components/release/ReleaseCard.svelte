<script lang="ts">
  import { creditOf, releaseTitle, releaseYear, type Release } from "@/lib/library";
  import { inertia } from "@inertiajs/svelte";
  import CreditLinks from "@/components/release/CreditLinks.svelte";
  import ReleaseCover from "@/components/release/ReleaseCover.svelte";

  let {
    release,
    subtitle = "artist",
    loading = "lazy",
  }: {
    release: Release;
    subtitle?: "artist" | "year";
    loading?: "eager" | "lazy";
  } = $props();

  const releaseHref = $derived(`/releases/${release.id}`);
  const albumArtist = $derived(creditOf(release.credits, "albumartist"));
  const year = $derived(releaseYear(release));
</script>

<article class="flex min-w-0 flex-col gap-1">
  <a href={releaseHref} use:inertia={{ prefetch: true }} tabindex="-1" aria-hidden="true">
    <ReleaseCover {release} {loading} class="w-full" />
  </a>
  <div class="flex flex-col items-start text-xs">
    <a
      href={releaseHref}
      use:inertia={{ prefetch: true }}
      class="max-w-full truncate text-neutral-900 link"
      title={release.title ?? undefined}
    >
      {releaseTitle(release)}
    </a>
    {#if subtitle === "artist"}
      <span class="max-w-full truncate text-neutral-500" title={albumArtist?.name}>
        <CreditLinks credit={albumArtist} />
      </span>
    {:else if year}
      <span class="text-neutral-500">{year}</span>
    {/if}
  </div>
</article>
