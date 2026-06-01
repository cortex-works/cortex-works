import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Tauri's dev server runs on 1420; Vite must not replace it.
const host = process.env.TAURI_DEV_HOST;

export default defineConfig(async () => ({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1422,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1423,
        }
      : undefined,
    watch: {
      // Ignore Rust artifacts so Vite doesn't thrash on cargo builds.
      ignored: ["**/src-tauri/**"],
    },
  },
}));
