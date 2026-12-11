import { useCallback, useEffect, useRef, useState } from "react";
import { fetchProviders, probeProvider } from "./api";
import { isDesktop, openProviderLogin } from "./desktop";
import type { ProviderStatus } from "./types";

/** How often a pending sign-in is re-checked, and for how long. */
const POLL_INTERVAL_MS = 2_500;
const POLL_ATTEMPTS = 72; // 3 minutes

/** Event other surfaces listen for when a provider becomes usable. */
export const PROVIDERS_CHANGED_EVENT = "bark-providers-changed";

/** The server's own verdict, with a fallback for older payloads. */
function usable(provider: ProviderStatus | null | undefined): boolean {
  if (!provider) return false;
  if (provider.selectable !== undefined) return provider.selectable;
  return Boolean(
    provider.available &&
      provider.runnable !== false &&
      provider.authenticated === true,
  );
}

function replaceProvider(
  current: ProviderStatus[],
  id: string,
  next: ProviderStatus,
): ProviderStatus[] {
  let found = false;
  const updated = current.map((item) => {
    if (item.id !== id) return item;
    found = true;
    return next;
  });
  return found ? updated : [...current, next];
}

export interface ProviderAuth {
  providers: ProviderStatus[];
  loading: boolean;
  busyId: string | null;
  waitingId: string | null;
  note: string | null;
  setNote: (note: string | null) => void;
  refresh: (force?: boolean) => Promise<void>;
  connect: (provider: ProviderStatus) => Promise<void>;
  verify: (provider: ProviderStatus) => Promise<boolean>;
  stopWaiting: () => void;
}

/**
 * One provider workflow for every surface: load statuses, open the provider's
 * own sign-in, then poll until the server confirms it is usable.
 *
 * The server is the source of truth (`selectable`); this hook never guesses
 * that a provider works just because its CLI is installed. A provider whose
 * probe resolved outranks an older list response that was already in flight,
 * so a slow refresh can never flip a just-verified agent back to "sign in".
 */
export function useProviderAuth(): ProviderAuth {
  const [providers, setProviders] = useState<ProviderStatus[]>([]);
  const [loading, setLoading] = useState(true);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [waitingId, setWaitingId] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const timer = useRef<number | null>(null);
  const attempts = useRef(0);
  const mounted = useRef(true);
  /** Identity token so an instance can ignore the event it dispatched. */
  const instance = useRef<object>({});
  /** Monotonic tick: refreshes and probes race for the same provider. */
  const clock = useRef(0);
  const providerTick = useRef<Map<string, number>>(new Map());

  const stopWaiting = useCallback(() => {
    if (timer.current !== null) {
      window.clearTimeout(timer.current);
      timer.current = null;
    }
    attempts.current = 0;
    setWaitingId(null);
  }, []);

  const commit = useCallback((provider: ProviderStatus) => {
    if (!mounted.current) return;
    providerTick.current.set(provider.id, ++clock.current);
    setProviders((current) => replaceProvider(current, provider.id, provider));
  }, []);

  const refresh = useCallback(async (force = false) => {
    const myTick = ++clock.current;
    try {
      const next = await fetchProviders(force);
      if (!mounted.current) return;
      setProviders((current) => {
        const byId = new Map(current.map((provider) => [provider.id, provider]));
        for (const provider of next) {
          // A probe that started after this refresh already answered for this
          // provider; keep that answer instead of the older list snapshot.
          if ((providerTick.current.get(provider.id) ?? 0) > myTick) continue;
          byId.set(provider.id, provider);
        }
        return Array.from(byId.values()).filter(
          (provider) => provider.id !== "human",
        );
      });
    } catch {
      if (mounted.current) setProviders([]);
    } finally {
      if (mounted.current) setLoading(false);
    }
  }, []);

  useEffect(() => {
    mounted.current = true;
    void refresh();
    const onChanged = (event: Event) => {
      // Ignore the event this instance dispatched: its state is already fresh,
      // and a redundant refetch could race the probe that just succeeded.
      if ((event as CustomEvent<{ source?: object }>).detail?.source === instance.current) {
        return;
      }
      void refresh();
    };
    window.addEventListener(PROVIDERS_CHANGED_EVENT, onChanged);
    return () => {
      mounted.current = false;
      window.removeEventListener(PROVIDERS_CHANGED_EVENT, onChanged);
      if (timer.current !== null) window.clearTimeout(timer.current);
    };
  }, [refresh]);

  const announceConnected = useCallback((provider: ProviderStatus) => {
    setNote(`${provider.name} is connected. It now appears in thread pickers.`);
    // Thread surfaces listen for this and reload the working-provider list.
    window.dispatchEvent(
      new CustomEvent(PROVIDERS_CHANGED_EVENT, {
        detail: { source: instance.current },
      }),
    );
  }, []);

  const poll = useCallback(
    (provider: ProviderStatus) => {
      stopWaiting();
      attempts.current = 0;
      setWaitingId(provider.id);
      setBusyId(provider.id);
      setNote(`Waiting for ${provider.name} sign-in… Finish in Terminal; this updates automatically.`);

      const tick = async () => {
        attempts.current += 1;
        const fresh = await probeProvider(provider.id).catch(() => null);
        if (!mounted.current) return;
        if (fresh) commit(fresh);
        if (usable(fresh)) {
          stopWaiting();
          setBusyId(null);
          announceConnected(fresh ?? provider);
          return;
        }
        if (attempts.current >= POLL_ATTEMPTS) {
          stopWaiting();
          setBusyId(null);
          setNote(
            `${provider.name} is still not signed in. Finish in Terminal, then choose Verify.`,
          );
          return;
        }
        timer.current = window.setTimeout(tick, POLL_INTERVAL_MS);
      };

      timer.current = window.setTimeout(tick, POLL_INTERVAL_MS);
    },
    [announceConnected, commit, stopWaiting],
  );

  const connect = useCallback(
    async (provider: ProviderStatus) => {
      stopWaiting();
      setNote(null);
      setBusyId(provider.id);
      try {
        if (isDesktop()) {
          const opened = await openProviderLogin(provider.id, provider.auth_command);
          if (!opened) {
            setBusyId(null);
            setNote(
              provider.auth_command
                ? `Could not open Terminal. Run \`${provider.auth_command}\`, then choose Verify.`
                : `${provider.name} does not expose a local sign-in command.`,
            );
            return;
          }
          poll(provider);
          return;
        }
        if (!provider.auth_command) {
          setBusyId(null);
          setNote(`${provider.name} does not expose a local sign-in command.`);
          return;
        }
        setBusyId(null);
        setNote(`Run \`${provider.auth_command}\` in your terminal, then choose Verify.`);
      } catch {
        setBusyId(null);
        setNote(`Could not start ${provider.name} sign-in. Run its login command manually.`);
      }
    },
    [poll, stopWaiting],
  );

  const verify = useCallback(
    async (provider: ProviderStatus) => {
      stopWaiting();
      setBusyId(provider.id);
      setNote(null);
      try {
        const fresh = await probeProvider(provider.id);
        if (!mounted.current) return false;
        if (fresh) commit(fresh);
        if (usable(fresh)) {
          announceConnected(fresh ?? provider);
          return true;
        }
        setNote(
          `${provider.name} is not connected yet. Finish sign-in, then choose Verify again.`,
        );
        return false;
      } catch {
        if (mounted.current) {
          setNote(`Could not verify ${provider.name}. Check that its CLI is installed.`);
        }
        return false;
      } finally {
        if (mounted.current) setBusyId(null);
      }
    },
    [announceConnected, commit, stopWaiting],
  );

  return {
    providers,
    loading,
    busyId,
    waitingId,
    note,
    setNote,
    refresh,
    connect,
    verify,
    stopWaiting,
  };
}
