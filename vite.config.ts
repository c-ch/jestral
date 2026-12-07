import inertia from "@inertiajs/vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";
import laravel from "laravel-vite-plugin";
import { defineConfig, lazyPlugins } from "vite-plus";

export default defineConfig({
  lint: {
    ignorePatterns: ["public/**", "storage/**", "target/**"],
    options: { denyWarnings: true, typeAware: true, typeCheck: true },
  },
  fmt: {
    ignorePatterns: ["**/*.md", "resources/views/**"],
    svelte: true,
    sortTailwindcss: {
      stylesheet: "./resources/css/app.css",
      functions: ["cn", "cva"],
      preserveWhitespace: true,
    },
  },
  plugins: lazyPlugins(() => [
    laravel({
      input: "resources/js/app.ts",
      refresh: ["resources/views/**"],
      // The Rust server uses HTTP by default.
      detectTls: false,
    }),
    inertia({ ssr: false }),
    svelte({ compilerOptions: { runes: true } }),
    tailwindcss(),
  ]),
  server: {
    host: "localhost",
    // The app writes to storage/ and Cargo to target/: neither is a change to the frontend.
    watch: { ignored: ["**/storage/**", "**/target/**"] },
  },
});
