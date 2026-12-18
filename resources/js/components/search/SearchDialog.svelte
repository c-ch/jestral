<script lang="ts">
  import { HttpCancelledError } from "@inertiajs/core";
  import { useHttp } from "@inertiajs/svelte";
  import { Search, X } from "@lucide/svelte";
  import { Debouncer } from "@tanstack/pacer";
  import { onDestroy } from "svelte";
  import ArtistCard from "@/components/artist/ArtistCard.svelte";
  import ReleaseCard from "@/components/release/ReleaseCard.svelte";
  import SearchRecording from "@/components/search/SearchRecording.svelte";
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
    Boolean(
      results?.recordings?.data.length ||
      results?.releases?.data.length ||
      results?.artists?.data.length,
    ),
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

  function play(recording: RecordingWithRelease, list: Array<RecordingWithRelease>) {
    if (recording.id === player.current?.recording.id) {
      player.togglePlay();
      return;
    }
    player.playRecordings(
      list.map((item) => ({ recording: item, release: item.release })),
      list.indexOf(recording),
    );
  }

  onDestroy(cancel);
</script>

<Dialog
  bind:this={dialog}
  onclose={reset}
  aria-label="Search library"
  class="flex-col items-center gap-5 px-4 pt-20 pb-4 open:flex"
>
  <div
    class="flex w-full max-w-2xl shrink-0 items-center gap-3 rounded-xl bg-white px-4 py-3.5 shadow-xl ring-6 ring-neutral-200"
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

  {#if results && hasResults}
    <div
      class="grid min-h-0 w-full max-w-5xl grid-cols-1 gap-8 overflow-y-auto overscroll-contain rounded-xl bg-white p-4 shadow-xl ring-6 ring-neutral-200 lg:auto-cols-fr lg:grid-flow-col"
    >
      <SearchSection
        title="Tracks"
        paginator={results.recordings}
        onpaginate={(url) => paginate("recordings", url)}
      >
        {#snippet children(recordings)}
          <div class="divide-y divide-neutral-200">
            {#each recordings as recording (recording.id)}
              <SearchRecording
                {recording}
                release={recording.release}
                current={recording.id === player.current?.recording.id}
                playing={!player.paused}
                onplay={() => play(recording, recordings)}
              />
            {/each}
          </div>
        {/snippet}
      </SearchSection>

      {#if results.releases?.data.length || results.artists?.data.length}
        <div class="@container flex flex-col gap-4">
          <SearchSection
            title="Releases"
            paginator={results.releases}
            onpaginate={(url) => paginate("releases", url)}
          >
            {#snippet children(releases)}
              <div class="grid grid-cols-2 gap-4 @sm:grid-cols-4 @xl:grid-cols-8">
                {#each releases as release (release.id)}
                  <ReleaseCard {release} loading="eager" />
                {/each}
              </div>
            {/snippet}
          </SearchSection>

          <SearchSection
            title="Artists"
            paginator={results.artists}
            onpaginate={(url) => paginate("artists", url)}
          >
            {#snippet children(artists)}
              <div class="grid grid-cols-4 gap-4 @xl:grid-cols-8">
                {#each artists as artist (artist.id)}
                  <ArtistCard {artist} />
                {/each}
              </div>
            {/snippet}
          </SearchSection>
        </div>
      {/if}
    </div>
  {/if}
</Dialog>
