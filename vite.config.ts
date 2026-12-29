import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  // Small fonts would otherwise be inlined as data: addresses, which the app's CSP blocks.
  build: { target: "chrome120", assetsInlineLimit: 0 },
});
