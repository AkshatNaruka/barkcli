import React, { useCallback, useEffect, useMemo, useState } from "react";
import {
  Area,
  AreaChart,
  CartesianGrid,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import {
  fetchUsage,
  type DailyUsage,
  type ModelUsage,
  type ProviderLimit,
  type ProviderUsage,
  type UsageData,
} from "../lib/api";
import { Icon } from "./Icon";
import { ProviderIcon } from "./ProviderIcon";

type WindowFilter = "24h" | "7d" | "30d" | "all";
type MetricMode = "tokens" | "cost";

const WINDOWS: Array<{ id: WindowFilter; label: string }> = [
  { id: "24h", label: "24h" },
  { id: "7d", label: "7d" },
  { id: "30d", label: "30d" },
  { id: "all", label: "All time" },
];

function formatTokens(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return "0";
  if (value >= 1_000_000_000) return `${(value / 1_000_000_000).toFixed(1)}B`;
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(value >= 10_000_000 ? 0 : 1)}M`;
  if (value >= 1_000) return `${(value / 1_000).toFixed(value >= 10_000 ? 0 : 1)}K`;
  return value.toLocaleString();
}

function formatUsd(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return "$0.00";
  if (value < 0.01) return "<$0.01";
  return `$${value.toFixed(2)}`;
}

/** "resets in 2h 15m" / "resets in 3d" from an ISO timestamp. */
function formatReset(iso?: string | null): string | null {
  if (!iso) return null;
  const then = new Date(iso).getTime();
  if (!Number.isFinite(then)) return null;
  const minutes = Math.round((then - Date.now()) / 60000);
  if (minutes <= 0) return "resetting now";
  if (minutes < 60) return `resets in ${minutes}m`;
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  if (hours < 24) return `resets in ${hours}h${rest ? ` ${rest}m` : ""}`;
  return `resets in ${Math.floor(hours / 24)}d ${hours % 24}h`;
}

function percentTone(percent: number): string {
  if (percent >= 90) return "is-critical";
  if (percent >= 70) return "is-high";
  return "is-normal";
}

function providerState(limit: ProviderLimit): { label: string; tone: string } {
  switch (limit.status) {
    case "ready":
      return { label: "Connected", tone: "is-ready" };
    case "sign_in_required":
      return { label: "Sign-in needed", tone: "is-warn" };
    case "not_installed":
      return { label: "Not installed", tone: "is-muted" };
    case "not_runnable":
      return { label: "Not runnable", tone: "is-muted" };
    case "auth_unknown":
      return { label: "Sign-in not confirmed", tone: "is-warn" };
    default:
      return { label: limit.status, tone: "is-muted" };
  }
}

function Stat({
  label,
  value,
  hint,
}: {
  label: string;
  value: string;
  hint?: string;
}) {
  return (
    <div className="rounded-lg border border-border bg-card/40 px-4 py-3">
      <div className="font-mono text-[19px] leading-none text-text">{value}</div>
      <div className="mt-1.5 text-[10px] uppercase tracking-[0.12em] text-muted">{label}</div>
      {hint ? <div className="mt-1 text-[10.5px] text-muted">{hint}</div> : null}
    </div>
  );
}

function UsageChart({
  daily,
  metric,
}: {
  daily: DailyUsage[];
  metric: MetricMode;
}) {
  if (daily.length === 0) {
    return (
      <div className="rounded-lg border border-dashed border-border px-4 py-10 text-center text-[12px] text-muted">
        No runs in this window yet. Start a thread and its tokens appear here.
      </div>
    );
  }
  const series = daily.map((day) => ({
    date: day.date.slice(5),
    value: metric === "tokens" ? day.tokens : Number(day.cost_usd.toFixed(4)),
  }));
  return (
    <div className="h-56 w-full">
      <ResponsiveContainer width="100%" height="100%">
        <AreaChart data={series} margin={{ top: 8, right: 8, bottom: 0, left: -18 }}>
          <defs>
            <linearGradient id="usage-fill" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="currentColor" stopOpacity={0.22} />
              <stop offset="100%" stopColor="currentColor" stopOpacity={0.02} />
            </linearGradient>
          </defs>
          <CartesianGrid stroke="var(--border)" strokeDasharray="3 3" vertical={false} />
          <XAxis
            dataKey="date"
            stroke="var(--muted)"
            tick={{ fontSize: 10 }}
            tickLine={false}
            axisLine={false}
          />
          <YAxis
            stroke="var(--muted)"
            tick={{ fontSize: 10 }}
            tickLine={false}
            axisLine={false}
            tickFormatter={(value: number) =>
              metric === "tokens" ? formatTokens(value) : `$${value}`
            }
          />
          <Tooltip
            contentStyle={{
              background: "var(--card)",
              border: "1px solid var(--border)",
              borderRadius: 8,
              fontSize: 11,
            }}
            formatter={(value) => {
              const amount = typeof value === "number" ? value : 0;
              return metric === "tokens"
                ? [formatTokens(amount), "Tokens"]
                : [formatUsd(amount), "Cost"];
            }}
          />
          <Area
            type="monotone"
            dataKey="value"
            stroke="var(--text)"
            strokeWidth={1.5}
            fill="url(#usage-fill)"
          />
        </AreaChart>
      </ResponsiveContainer>
    </div>
  );
}

function LimitCard({
  limit,
  local,
  onOpenProviders,
}: {
  limit: ProviderLimit;
  local?: ProviderUsage;
  onOpenProviders: () => void;
}) {
  const state = providerState(limit);
  const connected = limit.status === "ready";
  return (
    <div className="rounded-lg border border-border bg-card/40 p-4">
      <div className="flex items-center gap-2.5">
        <ProviderIcon id={limit.provider} name={limit.label} size={18} />
        <strong className="text-[12.5px] font-medium text-text">{limit.label}</strong>
        {limit.plan ? (
          <span className="rounded border border-border px-1.5 py-0.5 text-[9.5px] uppercase tracking-wide text-muted">
            {limit.plan}
          </span>
        ) : null}
        <span className={`ml-auto text-[10.5px] usage-provider-state ${state.tone}`}>
          {state.label}
        </span>
        {!connected ? (
          <button
            type="button"
            className="rounded border border-border px-1.5 py-0.5 text-[10px] text-text hover:border-border-strong"
            onClick={onOpenProviders}
          >
            Connect
          </button>
        ) : null}
      </div>

      {limit.windows.length > 0 ? (
        <div className="mt-3 space-y-3">
          {limit.windows.map((window) => {
            const reset = formatReset(window.resets_at);
            return (
              <div key={`${window.kind}-${window.label}`}>
                <div className="flex items-baseline justify-between text-[11px]">
                  <span className="text-muted">{window.label}</span>
                  <span className="font-mono text-text">{Math.round(window.used_percent)}%</span>
                </div>
                <div className={`usage-bar ${percentTone(window.used_percent)}`}>
                  <span style={{ width: `${Math.min(window.used_percent, 100)}%` }} />
                </div>
                <div className="mt-1 flex items-baseline justify-between text-[10px] text-muted">
                  <span>{window.detail ?? "used"}</span>
                  <span>{reset ?? "no reset reported"}</span>
                </div>
              </div>
            );
          })}
        </div>
      ) : null}

      {limit.windows.length === 0 && limit.note ? (
        <p className="mt-3 text-[11px] leading-relaxed text-muted">{limit.note}</p>
      ) : null}

      {local && local.runs_count > 0 ? (
        <div className="mt-3 border-t border-border/60 pt-2 text-[10.5px] text-muted">
          {formatTokens(
            local.input_tokens + local.output_tokens + local.cached_input_tokens,
          )}{" "}
          tokens · {local.runs_count} run{local.runs_count === 1 ? "" : "s"} ·{" "}
          {formatUsd(local.cost_usd)} est.
        </div>
      ) : null}
    </div>
  );
}

export function UsageView({ embedded = false }: { embedded?: boolean } = {}) {
  const [windowFilter, setWindowFilter] = useState<WindowFilter>("30d");
  const [metric, setMetric] = useState<MetricMode>("tokens");
  const [data, setData] = useState<UsageData | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [search, setSearch] = useState("");

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const next = await fetchUsage(windowFilter);
      setData(next);
      setError(null);
    } catch {
      setError("Could not read usage from the local server.");
    } finally {
      setLoading(false);
    }
  }, [windowFilter]);

  useEffect(() => {
    void load();
  }, [load]);

  const summary = data?.summary;
  const providers = data?.providers ?? [];

  const models = useMemo(() => {
    const list = [...(data?.models ?? [])];
    const query = search.trim().toLowerCase();
    const filtered = query
      ? list.filter(
          (model) =>
            model.model.toLowerCase().includes(query) ||
            model.provider.toLowerCase().includes(query),
        )
      : list;
    return filtered.sort((a, b) => b.cost_usd - a.cost_usd);
  }, [data?.models, search]);

  const localByProvider = useMemo(() => {
    const map = new Map<string, ProviderUsage>();
    for (const provider of providers) map.set(provider.provider, provider);
    return map;
  }, [providers]);

  const limits = useMemo(() => {
    const list = (data?.limits ?? []).filter(
      (limit) => limit.status !== "not_installed" || localByProvider.has(limit.provider),
    );
    // Connected providers first, then whoever needs attention.
    const order = (limit: ProviderLimit) => (limit.status === "ready" ? 0 : 1);
    return list.sort((a, b) => order(a) - order(b));
  }, [data?.limits, localByProvider]);

  const notInstalled = useMemo(
    () =>
      (data?.limits ?? []).filter(
        (limit) => limit.status === "not_installed" && !localByProvider.has(limit.provider),
      ).length,
    [data?.limits, localByProvider],
  );

  const openProviders = () =>
    window.dispatchEvent(new CustomEvent("bark-command", { detail: "settings-providers" }));

  const empty = !summary || summary.total_runs === 0;

  return (
    <div className="h-full overflow-y-auto bg-bg p-6 text-text">
      <div className="mx-auto max-w-6xl space-y-6">
        <header
          className={
            embedded
              ? "flex flex-wrap items-center justify-between gap-2 border-b border-border/80 pb-3"
              : "flex flex-col gap-3 border-b border-border/80 pb-4 md:flex-row md:items-end md:justify-between"
          }
        >
          {embedded ? (
            <p className="text-[11px] text-muted">
              Live quota from each provider, plus local token usage for this project.
            </p>
          ) : (
            <div>
              <h1 className="text-[17px] font-semibold tracking-tight text-text">Usage</h1>
              <p className="mt-1 max-w-2xl text-[11.5px] leading-relaxed text-muted">
                Provider quota and local token usage for this project. Quota comes from the
                provider when it exposes it; costs are estimates from public list prices.
              </p>
            </div>
          )}
          <div className="flex items-center gap-2">
            <div className="flex rounded-md border border-border bg-card/60 p-0.5 text-[11px]">
              {WINDOWS.map((option) => (
                <button
                  key={option.id}
                  type="button"
                  onClick={() => setWindowFilter(option.id)}
                  className={`rounded px-2.5 py-1 font-medium transition-colors ${
                    windowFilter === option.id
                      ? "bg-accent text-bg"
                      : "text-muted hover:text-text"
                  }`}
                >
                  {option.label}
                </button>
              ))}
            </div>
            <button
              type="button"
              onClick={() => void load()}
              disabled={loading}
              className="rounded-md border border-border p-1.5 text-muted hover:text-text disabled:opacity-50"
              title="Refresh usage"
              aria-label="Refresh usage"
            >
              <Icon name="refresh" size={13} className={loading ? "animate-spin" : ""} />
            </button>
          </div>
        </header>

        {error ? (
          <p className="rounded-md border border-amber-500/30 bg-amber-500/5 px-3 py-2 text-[11.5px] text-amber-400">
            {error}
          </p>
        ) : null}

        <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
          <Stat
            label="Tokens"
            value={summary ? formatTokens(summary.total_tokens) : "—"}
            hint={
              summary
                ? `${formatTokens(summary.cached_input_tokens)} cached reads`
                : undefined
            }
          />
          <Stat
            label="Estimated cost"
            value={summary ? formatUsd(summary.total_cost_usd) : "—"}
            hint="List-price equivalent"
          />
          <Stat
            label="Runs"
            value={summary ? String(summary.total_runs) : "—"}
            hint={
              summary
                ? `${summary.active_models} model${summary.active_models === 1 ? "" : "s"}`
                : undefined
            }
          />
          <Stat
            label="Cache hit"
            value={summary ? `${Math.round(summary.cache_hit_rate * 100)}%` : "—"}
            hint="Share of input served from cache"
          />
        </div>

        <section>
          <div className="mb-2 flex items-baseline justify-between">
            <h2 className="text-[12.5px] font-medium text-text">Provider limits</h2>
            <span className="text-[10.5px] text-muted">Live quota when the provider reports it</span>
          </div>
          {limits.length === 0 ? (
            <div className="rounded-lg border border-dashed border-border px-4 py-8 text-center text-[12px] text-muted">
              No agent is connected yet, so there is no quota to show.{" "}
              <button
                type="button"
                className="underline decoration-border-strong underline-offset-2 hover:text-text"
                onClick={openProviders}
              >
                Open provider setup
              </button>
            </div>
          ) : (
            <div className="grid gap-3 md:grid-cols-2">
              {limits.map((limit) => (
                <LimitCard
                  key={limit.provider}
                  limit={limit}
                  local={localByProvider.get(limit.provider)}
                  onOpenProviders={openProviders}
                />
              ))}
            </div>
          )}
          {notInstalled > 0 ? (
            <p className="mt-2 text-[10.5px] text-muted">
              {notInstalled} other agent{notInstalled === 1 ? " is" : "s are"} not installed, so
              they have no quota to read.
            </p>
          ) : null}
        </section>

        <section className="rounded-lg border border-border bg-card/40 p-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="text-[12.5px] font-medium text-text">Activity</h2>
            <div className="flex rounded-md border border-border bg-bg/40 p-0.5 text-[10.5px]">
              <button
                type="button"
                onClick={() => setMetric("tokens")}
                className={`rounded px-2 py-0.5 ${
                  metric === "tokens" ? "bg-accent text-bg" : "text-muted hover:text-text"
                }`}
              >
                Tokens
              </button>
              <button
                type="button"
                onClick={() => setMetric("cost")}
                className={`rounded px-2 py-0.5 ${
                  metric === "cost" ? "bg-accent text-bg" : "text-muted hover:text-text"
                }`}
              >
                Cost
              </button>
            </div>
          </div>
          <div className="mt-3">
            <UsageChart daily={data?.daily ?? []} metric={metric} />
          </div>
        </section>

        {empty ? (
          <section className="rounded-lg border border-dashed border-border px-4 py-10 text-center">
            <p className="text-[12.5px] text-text">No runs in this window.</p>
            <p className="mx-auto mt-1 max-w-md text-[11px] text-muted">
              Token counts come from completed and running threads. Start a thread, or widen
              the window to include older runs.
            </p>
            <button
              type="button"
              className="mt-3 rounded-md border border-border px-2.5 py-1 text-[11px] text-text hover:border-border-strong"
              onClick={() =>
                window.dispatchEvent(new CustomEvent("bark-command", { detail: "new-chat" }))
              }
            >
              Start a thread
            </button>
          </section>
        ) : (
          <section className="rounded-lg border border-border bg-card/40 p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <h2 className="text-[12.5px] font-medium text-text">By model</h2>
              <div className="flex items-center gap-2">
                <Icon name="search" size={12} className="text-muted" />
                <input
                  aria-label="Filter models or providers"
                  value={search}
                  onChange={(event) => setSearch(event.target.value)}
                  placeholder="Filter models or providers…"
                  className="w-52 rounded border border-border bg-bg/40 px-2 py-1 text-[11px] text-text placeholder:text-muted-subtle focus:border-border-strong focus:outline-none"
                />
              </div>
            </div>
            <div className="mt-3 overflow-x-auto">
              <table className="w-full text-left text-[11px]">
                <thead className="text-[9.5px] uppercase tracking-[0.12em] text-muted">
                  <tr>
                    <th className="py-1.5 pr-3 font-medium">Model</th>
                    <th className="py-1.5 pr-3 text-right font-medium">Input</th>
                    <th className="py-1.5 pr-3 text-right font-medium">Output</th>
                    <th className="py-1.5 pr-3 text-right font-medium">Cached</th>
                    <th className="py-1.5 pr-3 text-right font-medium">Runs</th>
                    <th className="py-1.5 text-right font-medium">Est. cost</th>
                  </tr>
                </thead>
                <tbody>
                  {models.map((model: ModelUsage) => (
                    <tr key={`${model.provider}-${model.model}`} className="border-t border-border/50">
                      <td className="py-1.5 pr-3">
                        <span className="font-mono text-[11px] text-text">{model.model}</span>
                        <span className="ml-1.5 text-[10px] text-muted">{model.provider}</span>
                      </td>
                      <td className="py-1.5 pr-3 text-right font-mono text-muted">
                        {formatTokens(model.input_tokens)}
                      </td>
                      <td className="py-1.5 pr-3 text-right font-mono text-muted">
                        {formatTokens(model.output_tokens)}
                      </td>
                      <td className="py-1.5 pr-3 text-right font-mono text-muted">
                        {formatTokens(model.cached_input_tokens)}
                      </td>
                      <td className="py-1.5 pr-3 text-right font-mono text-muted">
                        {model.runs_count}
                      </td>
                      <td className="py-1.5 text-right font-mono text-text">
                        {formatUsd(model.cost_usd)}
                      </td>
                    </tr>
                  ))}
                  {models.length === 0 ? (
                    <tr>
                      <td colSpan={6} className="py-4 text-center text-[11px] text-muted">
                        No models match “{search}”.
                      </td>
                    </tr>
                  ) : null}
                </tbody>
              </table>
            </div>
          </section>
        )}

        <p className="pb-2 text-[10.5px] leading-relaxed text-muted">
          Cost is an API-equivalent estimate from public list prices, not a bill. Subscription
          plans (Claude Max, ChatGPT Plus) are not charged per token.
        </p>
      </div>
    </div>
  );
}
