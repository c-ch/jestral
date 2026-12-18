<script lang="ts">
  import { HttpCancelledError } from "@inertiajs/core";
  import { useHttp } from "@inertiajs/svelte";
  import { Search, X } from "@lucide/svelte";
  import { Debouncer } from "@tanstack/pacer";
  import { onDestroy } from "svelte";
  import ReleaseCard from "@/components/release/ReleaseCard.svelte";
  import SearchArtist from "@/components/search/SearchArtist.svelte";
  import SearchRecording from "@/components/search/SearchRecording.svelte";
  import SearchRelease from "@/components/search/SearchRelease.svelte";
  import SearchSection from "@/components/search/SearchSection.svelte";
  import Button from "@/components/ui/Button.svelte";
  import Dialog from "@/components/ui/Dialog.svelte";
  import type { Artist, Recording, Release, SimplePaginator } from "@/lib/library";
  import { player } from "@/lib/player.svelte";

  type RecordingWithRelease = Recording & { release: Release };

  type Section = "recordings" | "releases" | "artists";

  type SearchResults = {
    q: string;
    recordings: SimplePaginator<RecordingWithRelease> | null;
    releases: SimplePaginator<Release> | null;
    artists: SimplePaginator<Artist> | null;
  };

  let query = $state("");
  let results = $state<SearchResults | null>(null);
  let dialog: Dialog;
  let input: HTMLInputElement | undefined;

  const request = useHttp<Record<string, never>, SearchResults>();
  const sectionRequests = {
    recordings: useHttp<Record<string, never>, SearchResults>(),
    releases: useHttp<Record<string, never>, SearchResults>(),
    artists: useHttp<Record<string, never>, SearchResults>(),
  };

  const hasResults = $derived(
    [results?.recordings, results?.releases, results?.artists].some((page) => page?.data.length),
  );

  export const toggle = () => dialog.toggle();

  function cancelRequests() {
    request.cancel();
    sectionRequests.recordings.cancel();
    sectionRequests.releases.cancel();
    sectionRequests.artists.cancel();
  }

  async function load(url: string) {
    cancelRequests();
    try {
      results = await request.get(url);
    } catch (error) {
      if (!(error instanceof HttpCancelledError)) throw error;
    }
  }

  async function paginate<K extends Section>(section: K, url: string) {
    const parsed = new URL(url, window.location.origin);
    parsed.searchParams.set("section", section);
    const sectionRequest = sectionRequests[section];
    sectionRequest.cancel();
    try {
      const response = await sectionRequest.get(`${parsed.pathname}${parsed.search}`);
      if (results && results.q === response.q) {
        results[section] = response[section];
      }
    } catch (error) {
      if (!(error instanceof HttpCancelledError)) throw error;
    }
  }

  const debouncedLoad = new Debouncer(load, { wait: 120 });

  function cancel() {
    debouncedLoad.cancel();
    cancelRequests();
  }

  function search() {
    const trimmed = query.trim();
    if (!trimmed) {
      cancel();
      results = null;
      return;
    }
    debouncedLoad.maybeExecute(`/search?${new URLSearchParams({ q: trimmed })}`);
  }

  function reset() {
    query = "";
    search();
  }

  onDestroy(cancel);
</script>

<Dialog
  bind:this={dialog}
  onclose={reset}
  aria-label="Search library"
  class="flex-col pt-20 open:flex"
>
  <div
    class="pointer-events-none z-10 -mt-2 -mb-10 shrink-0 [scrollbar-gutter:stable] overflow-x-hidden overflow-y-auto px-4 pt-2 pb-10"
  >
    <div
      class="pointer-events-auto mx-auto flex max-w-4xl items-center gap-3 rounded-xl bg-white px-4 py-3.5 shadow-xl ring-6 ring-neutral-200"
    >
      <Search class="size-5 shrink-0 text-neutral-400" aria-hidden="true" />
      <input
        bind:this={input}
        bind:value={query}
        type="search"
        placeholder="Search library…"
        autocomplete="off"
        spellcheck={false}
        oninput={search}
        class="w-full min-w-0 text-lg text-neutral-900 outline-none placeholder:text-neutral-400 [&::-webkit-search-cancel-button]:hidden"
      />
      {#if results && !hasResults}
        <span class="shrink-0 text-sm text-neutral-500">No results</span>
      {/if}
      {#if query}
        <Button
          variant="ghost"
          size="icon-xs"
          aria-label="Clear search"
          onclick={() => {
            reset();
            input?.focus();
          }}
        >
          <X />
        </Button>
      {/if}
    </div>
  </div>

  {#if results && hasResults}
    <div
      class="grid min-h-0 flex-1 [scrollbar-gutter:stable] overflow-x-hidden overflow-y-auto overscroll-contain"
    >
      <button
        type="button"
        tabindex="-1"
        aria-label="Close"
        onclick={(event) => event.currentTarget.closest("dialog")?.close()}
        class="col-start-1 row-start-1 cursor-default"
      ></button>
      <div class="pointer-events-none col-start-1 row-start-1 self-start px-4 pt-5 pb-8">
        <div
          class="mx-auto grid max-w-4xl grid-cols-1 gap-5 has-[[data-many]]:items-start md:auto-cols-fr md:grid-flow-col-dense md:auto-rows-[auto_1fr] md:has-[>:nth-child(3)]:*:nth-[1_of_[data-many]]:row-span-2"
        >
          <SearchSection
            title="Tracks"
            paginator={results.recordings}
            class="md:has-[>div>:nth-child(10)]:self-stretch"
            onpaginate={(url) => paginate("recordings", url)}
          >
            {#snippet item(recording)}
              <SearchRecording
                {recording}
                release={recording.release}
                current={recording.id === player.current?.recording.id}
                playing={player.playing}
                onplay={() => player.togglePlay([{ recording, release: recording.release }])}
              />
            {/snippet}
          </SearchSection>

          <SearchSection
            title="Releases"
            paginator={results.releases}
            manyLayout="grid"
            class="peer/releases"
            onpaginate={(url) => paginate("releases", url)}
          >
            {#snippet item(release, many)}
              {#if many}
                <ReleaseCard {release} loading="eager" />
              {:else}
                <SearchRelease {release} />
              {/if}
            {/snippet}
          </SearchSection>

          <SearchSection
            title="Artists"
            paginator={results.artists}
            manyLayout="columns"
            class="md:peer-data-many/releases:has-[>div>:nth-child(7)]:self-stretch"
            onpaginate={(url) => paginate("artists", url)}
          >
            {#snippet item(artist)}
              <SearchArtist {artist} />
            {/snippet}
          </SearchSection>
        </div>
      </div>
    </div>
  {/if}
</Dialog>
