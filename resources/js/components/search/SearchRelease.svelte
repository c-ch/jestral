<script lang="ts">
  import { inertia } from "@inertiajs/svelte";
  import CreditLinks from "@/components/release/CreditLinks.svelte";
  import ReleaseCover from "@/components/release/ReleaseCover.svelte";
  import { creditOf, releaseTitle, type Release } from "@/lib/library";

  let { release }: { release: Release } = $props();

  const href = $derived(`/releases/${release.id}`);
  const albumArtist = $derived(creditOf(release.credits, "albumartist"));
</script>

<div class="flex items-center gap-3 py-2 pr-1 hover:bg-neutral-50">
  <a {href} use:inertia={{ prefetch: true }} class="shrink-0" tabindex="-1" aria-hidden="true">
    <ReleaseCover {release} loading="eager" class="size-10" />
  </a>
  <div class="flex min-w-0 flex-1 flex-col items-start text-xs">
    <a
      {href}
      use:inertia={{ prefetch: true }}
      class="max-w-full truncate text-neutral-900 link"
      title={release.title ?? undefined}
    >
      {releaseTitle(release)}
    </a>
    <span class="max-w-full truncate text-neutral-500" title={albumArtist?.name}>
      <CreditLinks credit={albumArtist} />
    </span>
  </div>
</div>
