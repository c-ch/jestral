<script lang="ts">
  import { ChevronLeft, ChevronRight, Ellipsis } from "@lucide/svelte";
  import { inertia } from "@inertiajs/svelte";
  import { buttonVariants } from "@/components/ui/Button.svelte";
  import { cn } from "@/lib/cva.config";
  import type { PaginationLink } from "@/lib/library";

  let { links }: { links: Array<PaginationLink> } = $props();

  const previous = $derived(links.at(0)?.url ?? null);
  const next = $derived(links.at(-1)?.url ?? null);
  const pages = $derived(links.slice(1, -1));

  // UrlMethodPair bypasses @inertiajs/svelte's stale node.href fallback on reactive updates.
  const inertiaLink = (url: string) => ({ href: { url, method: "get" as const }, prefetch: true });

  const edgeLinkClass = cn(
    buttonVariants({ variant: "ghost", size: "icon-sm" }),
    "aria-disabled:pointer-events-none aria-disabled:opacity-50",
  );
</script>

{#snippet edgeLink(url: string | null, label: string, Icon: typeof ChevronLeft)}
  {#if url}
    <a class={edgeLinkClass} href={url} use:inertia={inertiaLink(url)} aria-label={label}>
      <Icon />
    </a>
  {:else}
    <span class={edgeLinkClass} aria-label={label} aria-disabled="true">
      <Icon />
    </span>
  {/if}
{/snippet}

<nav aria-label="Pagination" class="flex items-center gap-1">
  {@render edgeLink(previous, "Previous page", ChevronLeft)}

  <div class="grid auto-cols-[1fr] grid-flow-col gap-1">
    {#each pages as link}
      {#if link.url}
        <a
          class={cn(
            buttonVariants({ variant: link.active ? "outline" : "ghost", size: "sm" }),
            "min-w-8 px-2 text-xs font-normal tabular-nums",
          )}
          href={link.url}
          use:inertia={inertiaLink(link.url)}
          aria-label="Page {link.label}"
          aria-current={link.active ? "page" : undefined}
        >
          {link.label}
        </a>
      {:else}
        <span class="flex h-8 items-center justify-center" aria-hidden="true">
          <Ellipsis class="size-4" />
        </span>
      {/if}
    {/each}
  </div>

  {@render edgeLink(next, "Next page", ChevronRight)}
</nav>
