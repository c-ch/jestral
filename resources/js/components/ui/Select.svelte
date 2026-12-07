<script lang="ts" module>
  import type { VariantProps } from "cva";
  import { cva } from "@/lib/cva.config";

  const containerVariants = cva({
    base: "relative inline-flex items-center rounded-md bg-neutral-100 text-sm tracking-wide uppercase transition-all has-focus-visible:ring-3 has-focus-visible:ring-neutral-400/50 has-aria-invalid:ring-3 has-aria-invalid:ring-red-600/20 has-[select:disabled]:opacity-50",
    variants: {
      size: {
        default: "h-9",
        xs: "h-6 text-[0.6875rem]",
        sm: "h-8",
        lg: "h-10",
      },
    },
    defaultVariants: {
      size: "default",
    },
  });

  const labelVariants = cva({
    base: "flex h-full shrink-0 items-center border-r border-neutral-200 text-neutral-500",
    variants: {
      size: {
        default: "px-3",
        xs: "px-2",
        sm: "px-2.5",
        lg: "px-3.5",
      },
    },
    defaultVariants: {
      size: "default",
    },
  });

  const valueVariants = cva({
    base: "flex h-full min-w-0 flex-1 items-center text-neutral-700",
    variants: {
      size: {
        default: "pr-7 pl-3",
        xs: "pr-5 pl-2",
        sm: "pr-6.5 pl-2.5",
        lg: "pr-7.5 pl-3.5",
      },
    },
    defaultVariants: {
      size: "default",
    },
  });

  const iconVariants = cva({
    base: "pointer-events-none absolute size-4 text-neutral-500",
    variants: {
      size: {
        default: "right-2",
        xs: "right-1 size-3",
        sm: "right-1.5",
        lg: "right-2.5",
      },
    },
    defaultVariants: {
      size: "default",
    },
  });

  type SelectSize = NonNullable<VariantProps<typeof containerVariants>["size"]>;
</script>

<script lang="ts">
  import { ChevronDown } from "@lucide/svelte";
  import { cn } from "@/lib/cva.config";
  import type { HTMLSelectAttributes } from "svelte/elements";

  type Props = Omit<HTMLSelectAttributes, "size"> & {
    size?: SelectSize;
    label: string;
    placeholder?: string;
  };

  let {
    class: className,
    size = "default",
    value = $bindable(""),
    label,
    placeholder,
    children,
    ...rest
  }: Props = $props();
</script>

<label class={cn(containerVariants({ size }), className)}>
  <span class={labelVariants({ size })}>{label}</span>
  <select
    bind:value
    class={cn(
      valueVariants({ size }),
      "appearance-none truncate bg-transparent font-medium tracking-wide uppercase outline-none has-[option[value='']:checked]:text-neutral-500",
    )}
    {...rest}
  >
    {#if placeholder}
      <option value="" disabled hidden>{placeholder}</option>
    {/if}
    {@render children?.()}
  </select>
  <ChevronDown class={iconVariants({ size })} />
</label>
