import { useCallback, useEffect, useState } from "react";
import { fetchProviderModels, fetchProviders, fetchRoles } from "./api";
import type { ProviderStatus, RoleDef } from "./types";
import { readLocal, writeLocal } from "./drafts";
import { loadApiKeySettings } from "./appSettings";
import { isWorkingProvider, providerBlockReason } from "./providerStatus";

export interface AgentChoice { backend: string; model: string; role: string; testCommand: string; }
export function useAgentSelection(scope: string) {
  const key = `bark:agent:v1:${scope}`;
  // A thread that never picked an agent inherits the Settings default. An
  // explicit per-thread choice always wins.
  const fallback = loadApiKeySettings();
  const [backend, changeBackend] = useState(() => {
    try {
      const saved = JSON.parse(readLocal(key) || "{}").backend || "";
      return saved || fallback.defaultBackend || "";
    } catch {
      return fallback.defaultBackend || "";
    }
  });
  const [model, changeModel] = useState(() => {
    try {
      const saved = JSON.parse(readLocal(key) || "{}");
      const value = saved.model || (saved.backend ? "" : fallback.defaultModel || "");
      if (value === "opencode/deepseek-v4.1-flash-free") return "opencode/pulse-alpha-free";
      return value;
    } catch {
      return fallback.defaultModel || "";
    }
  });
  const [role, setRole] = useState(() => { try { return JSON.parse(readLocal(key) || "{}").role || "builder"; } catch { return "builder"; } });
  const [testCommand, setTestCommand] = useState(() => { try { return JSON.parse(readLocal(key) || "{}").testCommand || ""; } catch { return ""; } });
  const [providers, setProviders] = useState<ProviderStatus[]>([]);
  const [allProviders, setAllProviders] = useState<ProviderStatus[]>([]);
  const [roles, setRoles] = useState<RoleDef[]>([]);
  const [modelOptions, setModelOptions] = useState<string[]>([]);
  const [loading, setLoading] = useState(true);
  const [refresh, setRefresh] = useState(0);
  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    Promise.all([fetchProviders(), fetchRoles()]).then(([all, nextRoles]) => {
      if (cancelled) return;
      const visible = all.filter((provider) => !["fake", "human"].includes(provider.id));
      const working = visible.filter(isWorkingProvider);
      setProviders(working); setAllProviders(visible); setRoles(nextRoles);
      // Thread surfaces only list providers confirmed working. A saved id that
      // is now blocked stays in place and is explained in the composer instead
      // of being silently swapped for a different agent.
      changeBackend((current: string) => current || working[0]?.id || "");
    }).catch(() => { if (!cancelled) setProviders([]); }).finally(() => { if (!cancelled) setLoading(false); });
    return () => { cancelled = true; };
  }, [refresh]);

  useEffect(() => {
    const recheck = () => setRefresh((value) => value + 1);
    window.addEventListener("bark-providers-changed", recheck);
    return () => window.removeEventListener("bark-providers-changed", recheck);
  }, []);
  useEffect(() => {
    let cancelled = false;
    setModelOptions([]);
    if (backend) void fetchProviderModels(backend).then((options) => { if (!cancelled) setModelOptions(options); }).catch(() => {});
    return () => { cancelled = true; };
  }, [backend]);
  const setBackend = useCallback((value: string) => {
    changeBackend(value); changeModel(""); writeLocal(key, JSON.stringify({ backend: value, model: "" }));
  }, [key]);
  const setModel = useCallback((value: string) => {
    changeModel(value); writeLocal(key, JSON.stringify({ backend, model: value }));
  }, [backend, key]);
  const selectChoice = useCallback((nextBackend: string, nextModel: string) => {
    changeBackend(nextBackend);
    changeModel(nextModel);
    writeLocal(key, JSON.stringify({ backend: nextBackend, model: nextModel, role, testCommand }));
  }, [key, role, testCommand]);
  const restoreChoice = (provider: string, selectedModel: string) => { changeBackend(provider); changeModel(selectedModel); };
  useEffect(() => { if (!loading && backend) writeLocal(key, JSON.stringify({ backend, model, role, testCommand })); }, [key, backend, model, role, testCommand, loading]);
  const selected = providers.find((provider) => provider.id === backend);
  const blockedSelected = selected ? undefined : allProviders.find((provider) => provider.id === backend);
  const ready = Boolean(selected && isWorkingProvider(selected));
  const readiness = loading
    ? "Checking agents…"
    : selected
    ? "Ready"
    : blockedSelected
    ? `${blockedSelected.name}: ${providerBlockReason(blockedSelected).toLowerCase()}`
    : "Connect an agent in Settings to use it here";
  return { backend, setBackend, model, setModel, selectChoice, restoreChoice, role, setRole, testCommand, setTestCommand, providers, roles, modelOptions, loading, ready, readiness, selected, blockedSelected,
    recheck: () => setRefresh((value) => value + 1), choice: { backend, model, role, testCommand } as AgentChoice };
}
export type AgentSelection = ReturnType<typeof useAgentSelection>;
