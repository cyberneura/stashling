import { svelte } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [tailwindcss(), svelte()],
  clearScreen: false,
  server: {
    // Must match devUrl in tauri.conf.json.
    port: 1441,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**'] },
  },
});
