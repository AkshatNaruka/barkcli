import { isDemoMode } from "./demoMode";

export type WsHealth = "connected" | "connecting" | "reconnecting" | "disconnected" | "demo";
type WsHealthListener = (health: WsHealth) => void;

const wsHealthListeners = new Set<WsHealthListener>();
let wsHealthState: WsHealth = "disconnected";

export function setWsHealth(next: WsHealth): void {
  if (wsHealthState === next) return;
  wsHealthState = next;
  for (const listener of Array.from(wsHealthListeners)) {
    try {
      listener(next);
    } catch {}
  }
}

export function getWsHealth(): WsHealth {
  if (isDemoMode()) return "demo";
  return wsHealthState;
}

export function subscribeWsHealth(listener: WsHealthListener): () => void {
  wsHealthListeners.add(listener);
  try {
    listener(getWsHealth());
  } catch {}
  return () => {
    wsHealthListeners.delete(listener);
  };
}
