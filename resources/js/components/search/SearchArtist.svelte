<script lang="ts">
  import { inertia } from "@inertiajs/svelte";
  import ArtistImage from "@/components/artist/ArtistImage.svelte";
  import type { Artist } from "@/lib/library";

  let { artist }: { artist: Artist } = $props();
</script>

<a
  href="/artists/{artist.id}"
  use:inertia={{ prefetch: true }}
  class="flex min-w-0 items-center gap-3 py-2 pr-1 text-xs text-neutral-900 link -outline-offset-3 hover:bg-neutral-50"
>
  <ArtistImage class="size-10 shrink-0" />
  <span class="truncate" title={artist.name}>{artist.name}</span>
</a>
