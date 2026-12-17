<script lang="ts">
  import { page } from "@inertiajs/svelte";
  import { onMount, type Snippet } from "svelte";
  import AppFooter from "@/components/AppFooter.svelte";
  import SearchDialog from "@/components/search/SearchDialog.svelte";
  import Pagination from "@/components/ui/Pagination.svelte";
  import { registerHotkeys } from "@/lib/hotkeys";
  import type { Paginator } from "@/lib/library";

  let { children }: { children: Snippet } = $props();

  let searchDialog: SearchDialog;

  const releases = $derived(page.props.releases as Paginator<unknown> | undefined);

  onMount(() => registerHotkeys({ toggleSearch: () => searchDialog.toggle() }));
</script>

<main class="flex h-screen flex-col bg-white">
  <div class="relative min-h-0 flex-1">
    <div class="relative h-full overflow-auto">
      {@render children()}
    </div>
    <SearchDialog bind:this={searchDialog} />
  </div>
  <AppFooter>
    {#if releases && releases.last_page > 1}
      <Pagination links={releases.links} />
    {/if}
  </AppFooter>
</main>
