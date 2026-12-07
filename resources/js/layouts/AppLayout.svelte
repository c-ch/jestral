<script lang="ts">
  import { page } from "@inertiajs/svelte";
  import type { Snippet } from "svelte";
  import AppFooter from "@/components/AppFooter.svelte";
  import Pagination from "@/components/ui/Pagination.svelte";
  import type { Paginator } from "@/lib/library";

  let { children }: { children: Snippet } = $props();

  const releases = $derived(page.props.releases as Paginator<unknown> | undefined);
</script>

<main class="flex h-screen flex-col bg-white">
  <div class="relative min-h-0 flex-1 overflow-auto">
    {@render children()}
  </div>
  <AppFooter>
    {#if releases && releases.last_page > 1}
      <Pagination links={releases.links} />
    {/if}
  </AppFooter>
</main>
