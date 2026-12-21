import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig(({ }) => {
  // GitHub Pages serves project sites under /<reponame>/ — derive base from
  // the Actions env (GITHUB_REPOSITORY=owner/repo) and allow an override.
  const repoFromActions = process.env.GITHUB_REPOSITORY?.split("/")[1];
  const base = process.env.PAGES_BASE || (repoFromActions ? `/${repoFromActions}/` : "/");
  return {
    plugins: [react()],
    base,
    server: {
      proxy: {
        "/api": "http://localhost:4321",
        "/ws": { target: "ws://localhost:4321", ws: true },
      },
    },
    build: {
      outDir: "dist",
      assetsInlineLimit: 0,
      rollupOptions: {
        output: {
          entryFileNames: "assets/[name].js",
          chunkFileNames: "assets/[name].js",
          assetFileNames: "assets/[name].[ext]",
          manualChunks(id) {
            if (!id.includes("node_modules") || id.endsWith(".css")) return undefined;
            if (
              id.includes("/node_modules/react/") ||
              id.includes("/node_modules/react-dom/") ||
              id.includes("/node_modules/scheduler/")
            ) {
              return "vendor-react";
            }
            if (
              id.includes("/node_modules/recharts/") ||
              id.includes("/node_modules/victory-vendor/") ||
              id.includes("/node_modules/react-smooth/")
            ) {
              return "vendor-charts";
            }
            if (
              id.includes("/node_modules/@xyflow/") ||
              id.includes("/node_modules/@dagrejs/")
            ) {
              return "vendor-flow";
            }
            if (
              id.includes("/node_modules/3d-force-graph/") ||
              id.includes("/node_modules/three/") ||
              id.includes("/node_modules/three-")
            ) {
              return "vendor-3d";
            }
            if (id.includes("/node_modules/@dnd-kit/")) {
              return "vendor-dnd";
            }
            if (
              id.includes("/node_modules/react-markdown/") ||
              id.includes("/node_modules/remark-") ||
              id.includes("/node_modules/rehype-") ||
              id.includes("/node_modules/highlight.js/") ||
              id.includes("/node_modules/lowlight/") ||
              id.includes("/node_modules/micromark") ||
              id.includes("/node_modules/mdast-") ||
              id.includes("/node_modules/hast-") ||
              id.includes("/node_modules/unist-") ||
              id.includes("/node_modules/unified/") ||
              id.includes("/node_modules/vfile")
            ) {
              return "vendor-markdown";
            }
            if (id.includes("/node_modules/js-yaml/")) {
              return "vendor-yaml";
            }
            if (id.includes("/node_modules/lucide-react/")) {
              return "vendor-icons";
            }
            return undefined;
          },
        },
      },
    },
  };
});
