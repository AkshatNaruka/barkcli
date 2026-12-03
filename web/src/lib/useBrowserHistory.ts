import { useCallback, useState } from "react";
import { emptyHistory, historyBack, historyForward, historyPush, normalizeBrowserUrl, type BrowserHistory } from "./inbuiltBrowser";

/** Inbuilt browser navigation state: current URL, back/forward, reload. */
export function useBrowserHistory(initial: string | null = null) {
  const [history, setHistory] = useState<BrowserHistory>(() => (initial ? historyPush(emptyHistory(), initial) : emptyHistory()));
  const [reloadKey, setReloadKey] = useState(0);
  const url = history.entries[history.index] ?? null;

  const navigate = useCallback((raw: string) => {
    const next = normalizeBrowserUrl(raw);
    if (!next) return;
    setHistory((h) => historyPush(h, next));
    setReloadKey((k) => k + 1);
  }, []);

  return {
    url,
    reloadKey,
    navigate,
    back: useCallback(() => setHistory(historyBack), []),
    forward: useCallback(() => setHistory(historyForward), []),
    reload: useCallback(() => setReloadKey((k) => k + 1), []),
    canBack: history.index > 0,
    canForward: history.index < history.entries.length - 1,
  };
}
