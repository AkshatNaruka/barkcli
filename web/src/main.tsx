import React from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { ThemeProvider } from "./lib/theme.tsx";
import { isDemoMode } from "./lib/demoMode";
import { hydrateSettings } from "./lib/settingsHydrate";
// React Flow's stylesheet loads at entry so our custom theme block in
// index.css always wins the cascade (lazy-chunk CSS would otherwise be
// injected after index.css and restore RF's white defaults).
import "@xyflow/react/dist/style.css";
import "@fontsource-variable/inter/wght.css";
import "@fontsource/jetbrains-mono/400.css";
import "@fontsource/jetbrains-mono/500.css";
import "./index.css";

// Installable web app (Notion/Linear-style): register the service worker for
// offline support. Production only — the dev server must not cache modules.
if (import.meta.env.PROD && "serviceWorker" in navigator) {
  window.addEventListener("load", () => {
    navigator.serviceWorker.register("./sw.js").catch(() => {
      /* unsupported context (e.g. file://) — the app still works online */
    });
  });
}

function mountApp() {
  const root = createRoot(document.getElementById("root")!);
  root.render(
    <ThemeProvider>
      <App />
    </ThemeProvider>
  );
}

// GitHub Pages / static hosting: no backend behind this page, so the demo
// API layer intercepts /api/* and serves local demo data (see lib/demo.ts).
if (isDemoMode()) {
  void import("./lib/demo")
    .then(({ installDemoApi }) => {
      installDemoApi();
    })
    .finally(mountApp);
} else {
  // Pull the authoritative settings once at startup so synchronous readers (the
  // composer's default agent, "open in editor") see them even if the user never
  // opens the Settings pane in this session.
  void hydrateSettings().catch(() => {
    /* the local server may not be up yet — cached values still render */
  });
  mountApp();
}
