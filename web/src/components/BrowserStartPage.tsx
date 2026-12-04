import { useEffect, useState } from "react";
import { Icon } from "./Icon";
import { fetchDevServers, type DevServer } from "../lib/api";
import { BROWSER_PRESETS } from "../lib/inbuiltBrowser";

/**
 * Empty state of the inbuilt browser: dev servers detected on common local
 * ports (checked when the page opens), then the usual presets.
 */
export function BrowserStartPage({ onOpen }: { onOpen: (url: string) => void }) {
  const [running, setRunning] = useState<DevServer[]>([]);

  useEffect(() => {
    let live = true;
    void fetchDevServers().then((servers) => {
      if (live) setRunning(servers);
    });
    return () => {
      live = false;
    };
  }, []);

  const runningUrls = new Set(running.map((s) => s.url));
  const presets = BROWSER_PRESETS.filter((url) => !runningUrls.has(url));

  return (
    <div className="flex flex-1 flex-col items-center justify-center px-6 text-center">
      <div className="mb-3 flex h-10 w-10 items-center justify-center rounded-xl border border-border/70 bg-surface/50 text-muted">
        <Icon name="globe" size={20} />
      </div>
      <h3 className="text-[13px] font-semibold text-text">No preview yet</h3>
      <p className="mt-1 max-w-[260px] text-[11.5px] leading-relaxed text-muted">
        Enter a URL above, or open a local server.
      </p>
      <div className="mt-3 flex flex-wrap items-center justify-center gap-1.5">
        {running.map((server) => (
          <button
            key={server.url}
            type="button"
            onClick={() => onOpen(server.url)}
            className="flex items-center gap-1.5 rounded-md border border-border-strong bg-surface px-2 py-1 font-mono text-[10.5px] text-text transition-colors hover:bg-surface/70 cursor-pointer"
          >
            <span className="size-1.5 rounded-full bg-emerald-400" aria-hidden="true" />
            {server.url.replace("http://", "")}
            <span className="text-muted">running</span>
          </button>
        ))}
        {presets.map((url) => (
          <button
            key={url}
            type="button"
            onClick={() => onOpen(url)}
            className="rounded-md border border-border/60 bg-surface/30 px-2 py-1 font-mono text-[10.5px] text-muted-strong transition-colors hover:border-border-strong hover:bg-surface hover:text-text cursor-pointer"
          >
            {url.replace("http://", "")}
          </button>
        ))}
      </div>
    </div>
  );
}
