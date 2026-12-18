<script lang="ts" generics="T extends { id: string }">
  import { ChevronLeft, ChevronRight } from "@lucide/svelte";
  import type { Snippet } from "svelte";
  import Button from "@/components/ui/Button.svelte";
  import { cn } from "@/lib/cva.config";
  import type { SimplePaginator } from "@/lib/library";

  type Props = {
    title: string;
    paginator: SimplePaginator<T> | null | undefined;
    manyLayout?: "rows" | "columns" | "grid";
    class?: string;
    onpaginate: (url: string) => void;
    item: Snippet<[T, boolean]>;
  };

  let {
    title,
    paginator,
    manyLayout = "rows",
    class: className,
    onpaginate,
    item,
  }: Props = $props();
</script>

{#if paginator && paginator.data.length > 0}
  {@const paged = Boolean(paginator.prev_page_url || paginator.next_page_url)}
  {@const slots = paged ? paginator.per_page : paginator.data.length}
  {@const many = slots > 4}
  {@const mode = many ? manyLayout : "rows"}
  <section
    data-many={many ? "" : undefined}
    class={cn(
      "@container pointer-events-auto flex flex-col gap-3 rounded-xl bg-white p-4 shadow-xl ring-6 ring-neutral-200",
      className,
    )}
  >
    <header class="flex items-center justify-between gap-2">
      <h2 class="text-xs font-medium tracking-wide text-neutral-400 uppercase">{title}</h2>
      {#if paged}
        <div class="-my-1 -mr-1.5 flex items-center gap-0.5">
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label="Previous {title.toLowerCase()}"
            disabled={!paginator.prev_page_url}
            onclick={() => paginator.prev_page_url && onpaginate(paginator.prev_page_url)}
          >
            <ChevronLeft />
          </Button>
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label="Next {title.toLowerCase()}"
            disabled={!paginator.next_page_url}
            onclick={() => paginator.next_page_url && onpaginate(paginator.next_page_url)}
          >
            <ChevronRight />
          </Button>
        </div>
      {/if}
    </header>
    <div
      class={cn(
        "grid",
        mode !== "grid" && "overflow-y-clip *:-mt-px *:border-neutral-200 *:not-empty:border-t",
        mode === "rows" && "grid-cols-1",
        mode === "columns" && "grid-cols-2 gap-x-4 @xl:grid-cols-4",
        mode === "grid" && "grid-cols-4 gap-4 @xl:grid-cols-8",
        many && "grow auto-rows-fr",
      )}
    >
      {#each paginator.data as entry (entry.id)}
        {@render item(entry, many)}
      {/each}
      <!-- Pad short last pages so paging doesn't resize the bubble. -->
      {#each { length: slots - paginator.data.length }, blank (blank)}
        <div></div>
      {/each}
    </div>
  </section>
{/if}
