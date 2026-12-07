import "../css/app.css";
import { createInertiaApp, router } from "@inertiajs/svelte";
import AppLayout from "@/layouts/AppLayout.svelte";

void createInertiaApp({
  layout: (name) => (name === "Auth/SignIn" || name === "Error" ? undefined : AppLayout),
  progress: { color: "#a3a3a3" },
});

if (import.meta.env.DEV) {
  document.addEventListener("laravel:restarted", (event) => {
    event.preventDefault();
    router.reload();
  });
}
