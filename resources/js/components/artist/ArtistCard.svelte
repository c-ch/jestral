<script lang="ts">
  import { inertia } from "@inertiajs/svelte";
  import ArtistImage from "@/components/artist/ArtistImage.svelte";
  import type { Artist } from "@/lib/library";

  let { artist }: { artist: Artist } = $props();
</script>

<a
  href="/artists/{artist.id}"
  use:inertia={{ prefetch: true }}
  class="flex min-w-0 flex-col gap-1 text-center text-xs text-neutral-900 link"
>
  <ArtistImage />
  <span class="truncate" title={artist.name}>{artist.name}</span>
</a>
