<script lang="ts">
  import { router } from "@inertiajs/svelte";
  import ReleaseCard from "@/components/release/ReleaseCard.svelte";
  import Select from "@/components/ui/Select.svelte";
  import type { Paginator, Release } from "@/lib/library";

  type Props = {
    releases: Paginator<Release>;
    sort: keyof typeof orders;
    order: "asc" | "desc";
  };

  let { releases, sort, order }: Props = $props();

  const chronological = [
    ["desc", "Newest first"],
    ["asc", "Oldest first"],
  ] as const;
  const listened = [
    ["desc", "Most listened"],
    ["asc", "Least listened"],
  ] as const;

  const orders = {
    date: chronological,
    added_at: chronological,
    play_count: listened,
    play_time: listened,
    last_played: chronological,
  };

  const submit = (event: Event & { currentTarget: HTMLSelectElement }) => {
    const form = event.currentTarget.form;
    if (form) router.get("/releases", Object.fromEntries(new FormData(form)));
  };
</script>

<div class="grid grid-cols-[repeat(auto-fill,minmax(10rem,1fr))] gap-4 p-4">
  <form class="col-span-full grid grid-cols-subgrid">
    <Select name="sort" value={sort} onchange={submit} label="Sort by" size="xs">
      <option value="date">Release Date</option>
      <option value="added_at">Date Added</option>
      <option value="play_count">Play count</option>
      <option value="play_time">Play time</option>
      <option value="last_played">Last played</option>
    </Select>
    <Select name="order" value={order} onchange={submit} label="Order" size="xs">
      {#each orders[sort] as [value, label] (value)}
        <option {value}>{label}</option>
      {/each}
    </Select>
  </form>

  {#each releases.data as release (release.id)}
    <ReleaseCard {release} />
  {/each}
</div>
