<script lang="ts" generics="T">
  import { ChevronLeft, ChevronRight } from "@lucide/svelte";
  import type { Snippet } from "svelte";
  import Button from "@/components/ui/Button.svelte";
  import type { SimplePaginator } from "@/lib/library";

  type Props = {
    title: string;
    paginator: SimplePaginator<T> | null | undefined;
    onpaginate: (url: string) => void;
    children: Snippet<[Array<T>]>;
  };

  let { title, paginator, onpaginate, children }: Props = $props();
</script>

{#if paginator && paginator.data.length > 0}
  <section class="flex flex-col gap-2">
    <header class="flex items-center justify-between gap-2">
      <h2 class="text-xs font-medium tracking-wide text-neutral-400 uppercase">{title}</h2>
      <div class="flex items-center gap-0.5">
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
    </header>
    {@render children(paginator.data)}
  </section>
{/if}
