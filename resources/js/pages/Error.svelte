<script lang="ts">
  import ErrorState from "@/components/ErrorState.svelte";

  let { error }: { error: { status: number; message: string } } = $props();
</script>

<main class="flex h-screen items-center justify-center bg-white p-4">
  <ErrorState title={error.message}>
    <a class="text-sm text-neutral-500 link" href="/">Go to the library</a>
  </ErrorState>
</main>
