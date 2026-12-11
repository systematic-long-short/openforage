import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import path from "node:path";

export default defineConfig({
  root: path.resolve(__dirname, "src/renderer"),
  base: "./",
  plugins: [react()],
  build: {
    outDir: path.resolve(__dirname, "app-out/renderer"),
    emptyOutDir: true,
    target: "chrome134",
    minify: "esbuild",
    assetsInlineLimit: 0,
    sourcemap: false,
  },
});
