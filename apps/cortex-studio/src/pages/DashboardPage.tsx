import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { IdeKey, MemoryEntry } from "../types/memory";

// ─────────────────────────────────────────────────────────────────────────────
// Local constants
// ─────────────────────────────────────────────────────────────────────────────

const IDE_COLORS: Record<IdeKey | string, string> = {
  vscode: "#3b82f6",
  cursor: "#a855f7",
  claude: "#f59e0b",
  windsurf: "#14b8a6",
  manual: "#6b7280",
  unknown: "#52525b",
};

const IDE_LABELS: Record<string, string> = {
  vscode: "VS Code",
  cursor: "Cursor",
  claude: "Claude",
  windsurf: "Windsurf",
  manual: "Manual",
  unknown: "Unknown",
};

// ─────────────────────────────────────────────────────────────────────────────
// Sub-components
// ─────────────────────────────────────────────────────────────────────────────

function StatCard({
  label,
  value,
  sub,
  accent,
}: {
  label: string;
  value: string | number;
  sub?: string;
  accent?: boolean;
}) {
  return (
    <div className="bg-surface-2 border border-border rounded-xl p-4 flex flex-col gap-1">
      <p className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">
        {label}
      </p>
      <p
        className={[
          "text-2xl font-bold leading-none",
          accent ? "text-accent" : "text-zinc-100",
        ].join(" ")}
      >
        {value}
      </p>
      {sub && <p className="text-[11px] text-zinc-600 mt-0.5">{sub}</p>}
    </div>
  );
}

function TeamStatCard({ label, value }: { label: string; value: string }) {
  return (
    <div className="bg-surface-3/60 rounded-lg p-3">
      <p className="text-[10px] text-zinc-500 uppercase tracking-wider mb-1">{label}</p>
      <p className="text-xl font-bold text-zinc-200">{value}</p>
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// DashboardPage
// ─────────────────────────────────────────────────────────────────────────────

export default function DashboardPage() {
  const [entries, setEntries] = useState<MemoryEntry[]>([]);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    invoke<MemoryEntry[]>("get_memories", { limit: 1000, since: null })
      .then(setEntries)
      .catch(() => {/* Running outside Tauri or daemon offline */ })
      .finally(() => setLoading(false));
  }, []);

  // ── Derived stats ─────────────────────────────────────────────────────────

  const totalMemories = entries.length;
  const uniqueCodebases = useMemo(() => new Set(entries.map(e => e.codebase)).size, [entries]);
  const uniqueModels = useMemo(
    () => [...new Set(entries.map(e => e.agent_model).filter(Boolean))].length,
    [entries],
  );

  const ideCounts = useMemo(() =>
    entries.reduce<Record<string, number>>((acc, e) => {
      acc[e.ide] = (acc[e.ide] ?? 0) + 1;
      return acc;
    }, {}),
    [entries],
  );

  const topIde = useMemo(() =>
    Object.entries(ideCounts).sort((a, b) => b[1] - a[1])[0],
    [ideCounts],
  );

  // Last 7 calendar days (today = index 6)
  const today = useMemo(() => new Date(), []);
  const days = useMemo(() =>
    Array.from({ length: 7 }, (_, i) => {
      const d = new Date(today);
      d.setDate(today.getDate() - (6 - i));
      return d;
    }),
    [today],
  );

  const dayCounts = useMemo(() =>
    days.map(d => {
      const key = d.toISOString().slice(0, 10);
      return {
        label: ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][d.getDay()],
        key,
        count: entries.filter(e => e.timestamp.slice(0, 10) === key).length,
        isToday: d.toISOString().slice(0, 10) === today.toISOString().slice(0, 10),
      };
    }),
    [days, entries, today],
  );

  const maxDay = Math.max(...dayCounts.map(d => d.count), 1);
  const thisWeek = dayCounts.reduce((s, d) => s + d.count, 0);

  if (loading) {
    return (
      <div className="px-6 py-5 text-[13px] text-zinc-500 animate-fade-in">
        Loading analytics…
      </div>
    );
  }

  return (
    <div className="px-6 py-5 animate-fade-in space-y-7 max-w-2xl">

      {/* ── Header ───────────────────────────────────────────────────────── */}
      <div>
        <h1 className="text-lg font-semibold text-zinc-100">Analytics</h1>
        <p className="text-[13px] text-zinc-500 mt-0.5">
          AI memory statistics captured across all sessions on this machine.
        </p>
      </div>

      {/* ── Local Stats ──────────────────────────────────────────────────── */}
      <section className="space-y-4">
        <h2 className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">
          Local · This Machine
        </h2>

        {/* KPI row */}
        <div className="grid grid-cols-3 gap-3">
          <StatCard
            label="Total Memories"
            value={totalMemories.toLocaleString()}
            sub={`${thisWeek} this week`}
          />
          <StatCard
            label="Codebases"
            value={uniqueCodebases}
            sub="tracked repos"
          />
          <StatCard
            label="Top IDE"
            value={topIde ? IDE_LABELS[topIde[0]] ?? topIde[0] : "—"}
            sub={topIde ? `${topIde[1].toLocaleString()} entries` : "no data"}
            accent
          />
        </div>

        {/* Activity chart */}
        <div className="bg-surface-2 border border-border rounded-xl p-4">
          <div className="flex items-center justify-between mb-4">
            <span className="text-[13px] font-medium text-zinc-300">
              Activity — Last 7 Days
            </span>
            <span className="text-[11px] text-zinc-600 font-mono">
              {thisWeek} entries
            </span>
          </div>
          <div className="flex items-end gap-1.5 h-14">
            {dayCounts.map(({ label, count, isToday }) => (
              <div key={label} className="flex-1 flex flex-col items-center gap-1.5">
                <div className="w-full flex items-end" style={{ height: "48px" }}>
                  <div
                    className={[
                      "w-full rounded-t-sm transition-all duration-300",
                      isToday ? "bg-accent" : "bg-accent/40",
                      count === 0 ? "opacity-30" : "",
                    ].join(" ")}
                    style={{
                      height: count > 0
                        ? `${Math.max((count / maxDay) * 48, 4)}px`
                        : "2px",
                    }}
                  />
                </div>
                <span
                  className={[
                    "text-[10px]",
                    isToday ? "text-accent font-semibold" : "text-zinc-600",
                  ].join(" ")}
                >
                  {label}
                </span>
              </div>
            ))}
          </div>
        </div>

        {/* IDE breakdown bars */}
        <div className="bg-surface-2 border border-border rounded-xl p-4 space-y-3">
          <p className="text-[11px] font-semibold uppercase tracking-widest text-zinc-600 mb-2">
            IDE Breakdown
          </p>
          {Object.entries(ideCounts)
            .sort((a, b) => b[1] - a[1])
            .map(([ide, count]) => (
              <div key={ide} className="flex items-center gap-3">
                <span
                  className="w-2 h-2 rounded-full shrink-0"
                  style={{ backgroundColor: IDE_COLORS[ide] ?? "#52525b" }}
                />
                <span className="text-[12px] text-zinc-400 font-mono w-20 truncate">
                  {IDE_LABELS[ide] ?? ide}
                </span>
                <div className="flex-1 h-1.5 bg-surface-3 rounded-full overflow-hidden">
                  <div
                    className="h-full rounded-full transition-all duration-500"
                    style={{
                      width: totalMemories > 0
                        ? `${(count / totalMemories) * 100}%`
                        : "0%",
                      backgroundColor: IDE_COLORS[ide] ?? "#52525b",
                    }}
                  />
                </div>
                <span className="text-[11px] text-zinc-500 font-mono w-8 text-right">
                  {count}
                </span>
              </div>
            ))}
          {uniqueModels > 0 && (
            <p className="text-[11px] text-zinc-600 pt-1 border-t border-border mt-1">
              {uniqueModels} distinct agent model{uniqueModels !== 1 ? "s" : ""} detected
            </p>
          )}
        </div>
      </section>

      {/* ── Team Cloud (mockup) ───────────────────────────────────────────── */}
      <section className="space-y-3">
        <h2 className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600 flex items-center gap-2">
          Team Cloud
          <span className="normal-case tracking-normal font-normal text-[10px] text-accent px-1.5 py-0.5 bg-accent-muted rounded-md">
            Coming Soon
          </span>
        </h2>

        <div className="relative rounded-xl border border-accent/20 bg-surface-2 overflow-hidden select-none">
          {/* Subtle gradient wash */}
          <div className="absolute inset-0 bg-gradient-to-br from-accent/5 via-transparent to-purple-900/10 pointer-events-none" />

          {/* Blurred content underneath the overlay */}
          <div className="relative p-4 blur-[2px] pointer-events-none">
            <div className="grid grid-cols-3 gap-3 mb-4">
              <TeamStatCard label="Active Members" value="7" />
              <TeamStatCard label="Global Rules Synced" value="23" />
              <TeamStatCard label="Entries Today" value="142" />
            </div>

            {/* Leaderboard mockup */}
            <div className="space-y-2">
              {[
                { name: "hero", entries: 201, pct: 100 },
                { name: "alice", entries: 178, pct: 89 },
                { name: "bob", entries: 134, pct: 67 },
                { name: "carol", entries: 91, pct: 45 },
              ].map(({ name, entries: n, pct }) => (
                <div key={name} className="flex items-center gap-3">
                  <span className="text-[12px] font-mono text-zinc-400 w-16">@{name}</span>
                  <div className="flex-1 h-1.5 bg-surface-3 rounded-full overflow-hidden">
                    <div
                      className="h-full rounded-full bg-accent/60"
                      style={{ width: `${pct}%` }}
                    />
                  </div>
                  <span className="text-[11px] text-zinc-500 font-mono w-8 text-right">{n}</span>
                </div>
              ))}
            </div>
          </div>

          {/* Frosted-glass "Coming Soon" pill */}
          <div className="absolute inset-0 flex items-center justify-center">
            <div className="bg-surface-1/90 backdrop-blur-sm border border-border rounded-xl px-5 py-3 flex items-center gap-2.5 shadow-card-hover">
              <span className="w-2 h-2 rounded-full bg-accent animate-pulse-slow" />
              <span className="text-[13px] font-medium text-zinc-200">
                Team Cloud — sign up for early access
              </span>
            </div>
          </div>
        </div>
      </section>

      {/* ── Feature Highlight (Omni-AST) ──────────────────────────────────── */}
      <section className="space-y-3 pb-8">
        <h2 className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600 flex items-center gap-2">
          Platform Highlights
        </h2>

        <div className="rounded-xl border border-border bg-surface-2 p-5 flex flex-col md:flex-row items-start gap-5 hover:border-zinc-700 transition-colors">
          <div className="w-10 h-10 rounded-lg bg-surface-3 border border-border flex items-center justify-center shrink-0">
            <svg className="w-5 h-5 text-accent" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
              <path d="M8 2l1.1 3 3 .1-2.4 1.8.9 3L8 8.2l-2.6 1.7.9-3L3.9 5.1l3-.1L8 2z" />
              <path d="M3 13h10" />
            </svg>
          </div>
          <div className="flex-1 min-w-0">
            <h3 className="text-[14px] font-medium text-zinc-100 flex items-center gap-2">
              Omni-AST Cross-Codebase Orchestration
              <span className="px-1.5 py-0.5 text-[9px] font-bold uppercase tracking-wider rounded bg-zinc-800 text-zinc-300">
                Phase 2
              </span>
            </h3>
            <p className="text-[13px] text-zinc-400 mt-2 leading-relaxed">
              Enable your autonomous AI agents to seamlessly bridge context across multiple related repositories. By leveraging structural AST synchronization instead of heavy string matching, Cortex Studio enables precise cross-codebase refactoring while keeping your context window token usage to an absolute minimum.
            </p>
            <div className="mt-4 flex flex-wrap gap-2">
              <span className="px-2 py-1 text-[11px] font-mono rounded bg-surface-3 text-zinc-400 border border-border">Zero-Token Mapping</span>
              <span className="px-2 py-1 text-[11px] font-mono rounded bg-surface-3 text-zinc-400 border border-border">AST Resolution</span>
              <span className="px-2 py-1 text-[11px] font-mono rounded bg-surface-3 text-zinc-400 border border-border">Network Topology</span>
            </div>
          </div>
        </div>
      </section>

    </div>
  );
}
