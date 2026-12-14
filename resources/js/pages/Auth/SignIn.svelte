<script lang="ts">
  import { Form, page } from "@inertiajs/svelte";
  import Button from "@/components/ui/Button.svelte";
  import Input from "@/components/ui/Input.svelte";
</script>

<main class="flex h-screen items-center justify-center bg-white p-4">
  <Form
    action="/sign-in"
    method="post"
    resetOnError={["password"]}
    class="flex w-full max-w-xs flex-col gap-3"
  >
    {#snippet children({ errors, processing })}
      <label class="flex flex-col gap-1 text-xs text-neutral-500">
        Username
        <Input
          name="username"
          autocomplete="username"
          required
          aria-invalid={errors.username ? true : undefined}
        />
      </label>
      <label class="flex flex-col gap-1 text-xs text-neutral-500">
        Password
        <Input name="password" type="password" autocomplete="current-password" required />
      </label>
      <p class="-my-1 h-3 text-[11px] leading-3 text-red-600 first-letter:uppercase">
        {errors.username ?? page.props.status ?? ""}
      </p>
      <Button type="submit" disabled={processing}>Sign in</Button>
    {/snippet}
  </Form>
</main>
