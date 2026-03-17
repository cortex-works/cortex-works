import { useEffect, useState, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";

// ─────────────────────────────────────────────────────────────────────────────
// Types — mirror the JSON returned by GET /fleet/network-map
// ─────────────────────────────────────────────────────────────────────────────

interface FleetNode {
  hostname: string;
  os: string;
  arch: string;
}

interface ActiveMirror {
  local_workspace: string;
  target_node: string;
  target_path?: string;
}

interface ScheduledJob {
  job_id: string;
  cron_expr: string;
  target_node: string;
  tool_name: string;
}

interface ActivePipeline {
  id: string;
  name: string;
  total_steps: number;
  current_step: number;
  status: "RUNNING" | "COMPLETED" | "FAILED";
}

interface FleetNetworkMap {
  fleet_status: "ONLINE" | "OFFLINE";
  active_nodes_count: number;
  nodes: FleetNode[];
  active_mirrors: ActiveMirror[];
  schedules: ScheduledJob[];
  pipelines: ActivePipeline[];
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

function osIcon(os: string): string {
  switch (os.toLowerCase()) {
    case "linux":   return "🐧";
    case "macos":
    case "darwin":  return "🍎";
    case "windows": return "🪟";
    default:        return "💻";
  }
}

function shortPath(p: string): string {
  const parts = p.split("/").filter(Boolean);
  if (parts.length <= 2) return p;
  return "…/" + parts.slice(-2).join("/");
}

// ─────────────────────────────────────────────────────────────────────────────
// Sub-components
// ─────────────────────────────────────────────────────────────────────────────

function StatusBadge({ status }: { status: "ONLINE" | "OFFLINE" }) {
  const online = status === "ONLINE";
  return (
    <span
      className={[
        "inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-[12px] font-semibold select-none",
        online
          ? "bg-emerald-500/10 text-emerald-400 ring-1 ring-emerald-500/25"
          : "bg-zinc-500/10   text-zinc-500   ring-1 ring-zinc-500/25",
      ].join(" ")}
    >
      <span
        className={[
          "w-1.5 h-1.5 rounded-full",
          online ? "bg-emerald-500 animate-pulse" : "bg-zinc-500",
        ].join(" ")}
      />
      {online ? "ONLINE" : "OFFLINE"}
    </span>
  );
}

function NodeCard({ node }: { node: FleetNode }) {
  return (
    <div className="flex items-start gap-3 p-4 rounded-xl border border-border bg-surface-2 hover:bg-surface-3 transition-colors duration-150">
      <span className="text-2xl leading-none mt-0.5 select-none">{osIcon(node.os)}</span>
      <div className="flex flex-col gap-1 min-w-0 flex-1">
        <span className="text-[13px] font-semibold text-zinc-100 truncate">{node.hostname}</span>
        <div className="flex items-center gap-1.5 flex-wrap">
          <span className="text-[10px] px-1.5 py-0.5 rounded bg-zinc-800 text-zinc-400 border border-zinc-700 font-mono">
            {node.os}
          </span>
          <span className="text-[10px] px-1.5 py-0.5 rounded bg-zinc-800 text-zinc-400 border border-zinc-700 font-mono">
            {node.arch}
          </span>
        </div>
      </div>
      {/* Connected indicator */}
      <span className="mt-1 w-2 h-2 rounded-full bg-emerald-500 shadow-[0_0_6px_rgba(52,211,153,0.6)] flex-shrink-0" />
    </div>
  );
}

function MirrorRow({ mirror, index }: { mirror: ActiveMirror; index: number }) {
  const dest = mirror.target_path
    ? `${mirror.target_node}:${shortPath(mirror.target_path)}`
    : mirror.target_node;

  return (
    <tr
      className={[
        "text-[12px]",
        index % 2 === 0 ? "bg-surface-2" : "bg-surface-1",
      ].join(" ")}
    >
      <td className="px-4 py-2.5 font-mono text-zinc-400 max-w-[220px] truncate" title={mirror.local_workspace}>
        {shortPath(mirror.local_workspace)}
      </td>
      <td className="px-2 py-2.5 text-zinc-600 text-center select-none">→</td>
      <td className="px-4 py-2.5 text-zinc-200 font-medium truncate" title={dest}>
        {dest}
      </td>
    </tr>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Header stat card
// ─────────────────────────────────────────────────────────────────────────────

function StatCard({ label, value, sub }: { label: string; value: string | number; sub?: string }) {
  return (
    <div className="flex flex-col gap-1 px-5 py-4 rounded-xl border border-border bg-surface-2">
      <span className="text-[11px] font-semibold uppercase tracking-widest text-zinc-600">{label}</span>
      <span className="text-[22px] font-bold text-zinc-100 leading-none">{value}</span>
      {sub && <span className="text-[11px] text-zinc-500">{sub}</span>}
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Scheduled Tasks table
// ─────────────────────────────────────────────────────────────────────────────

function ScheduleRow({ job, index }: { job: ScheduledJob; index: number }) {
  return (
    <tr className={["text-[12px]", index % 2 === 0 ? "bg-surface-2" : "bg-surface-1"].join(" ")}>
      <td className="px-4 py-2.5 font-mono text-zinc-500 text-[11px] max-w-[180px] truncate" title={job.job_id}>
        {job.job_id.slice(0, 8)}…
      </td>
      <td className="px-4 py-2.5 font-medium text-zinc-200 truncate">{job.target_node}</td>
      <td className="px-4 py-2.5 font-mono text-zinc-300 truncate">{job.tool_name}</td>
      <td className="px-4 py-2.5 font-mono text-zinc-400 text-[11px]">{job.cron_expr}</td>
    </tr>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Active Pipelines table
// ─────────────────────────────────────────────────────────────────────────────

function PipelineStatusBadge({ status }: { status: ActivePipeline["status"] }) {
  const cfg = {
    RUNNING:   { dot: "bg-yellow-400 animate-pulse", text: "text-yellow-400", ring: "ring-yellow-500/25", bg: "bg-yellow-500/10" },
    COMPLETED: { dot: "bg-emerald-500", text: "text-emerald-400", ring: "ring-emerald-500/25", bg: "bg-emerald-500/10" },
    FAILED:    { dot: "bg-red-500", text: "text-red-400", ring: "ring-red-500/25", bg: "bg-red-500/10" },
  }[status];

  return (
    <span className={`inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full text-[11px] font-semibold select-none ring-1 ${cfg.bg} ${cfg.text} ${cfg.ring}`}>
      <span className={`w-1.5 h-1.5 rounded-full ${cfg.dot}`} />
      {status}
    </span>
  );
}

function PipelineRow({ pipeline, index }: { pipeline: ActivePipeline; index: number }) {
  const progress = pipeline.status === "COMPLETED"
    ? `${pipeline.total_steps} / ${pipeline.total_steps}`
    : `Step ${pipeline.current_step + 1} of ${pipeline.total_steps}`;

  return (
    <tr className={["text-[12px]", index % 2 === 0 ? "bg-surface-2" : "bg-surface-1"].join(" ")}>
      <td className="px-4 py-2.5 font-mono text-zinc-500 text-[11px] max-w-[180px] truncate" title={pipeline.id}>
        {pipeline.id.slice(0, 8)}…
      </td>
      <td className="px-4 py-2.5 font-medium text-zinc-200 truncate">{pipeline.name}</td>
      <td className="px-4 py-2.5">
        <PipelineStatusBadge status={pipeline.status} />
      </td>
      <td className="px-4 py-2.5 text-zinc-400 tabular-nums">{progress}</td>
    </tr>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// FleetPage
// ─────────────────────────────────────────────────────────────────────────────

export default function FleetPage() {
  const [data, setData]       = useState<FleetNetworkMap | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError]     = useState<string | null>(null);
  const [lastRefresh, setLastRefresh] = useState<Date | null>(null);

  const fetchData = useCallback(async () => {
    try {
      const result = await invoke<FleetNetworkMap>("get_fleet_network_map");
      setData(result);
      setError(null);
      setLastRefresh(new Date());
    } catch (err) {
      setError(String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  // Initial load + auto-refresh every 5 s
  useEffect(() => {
    let active = true;
    fetchData();
    const id = setInterval(() => {
      if (active) fetchData();
    }, 5000);
    return () => {
      active = false;
      clearInterval(id);
    };
  }, [fetchData]);

  // ── Loading ───────────────────────────────────────────────────────────────
  if (loading) {
    return (
      <div className="flex flex-col items-center justify-center h-64 gap-3 animate-fade-in">
        <span className="w-6 h-6 rounded-full border-2 border-accent border-t-transparent animate-spin" />
        <span className="text-[13px] text-zinc-500">Connecting to fleet server…</span>
      </div>
    );
  }

  // ── Offline / error ───────────────────────────────────────────────────────
  if (error || !data) {
    return (
      <div className="px-6 py-5 animate-fade-in">
        <h1 className="text-lg font-semibold text-zinc-100 mb-1">Fleet Command Dashboard</h1>
        <div className="mt-8 flex flex-col items-center gap-4 text-center">
          <span className="text-4xl select-none">📡</span>
          <p className="text-[14px] font-medium text-zinc-300">Fleet server unreachable</p>
          <p className="text-[12px] text-zinc-500 max-w-sm leading-relaxed">
            {error ?? "Unknown error"}<br />
            Make sure <code className="px-1 bg-zinc-800 rounded text-zinc-300 text-[11px]">cortex-mcp</code> is running,
            then try refreshing.
          </p>
          <button
            onClick={fetchData}
            className="mt-2 px-4 py-1.5 rounded-md bg-accent/10 hover:bg-accent/20 border border-accent/20 text-accent text-[12px] font-medium transition-colors"
          >
            Retry
          </button>
        </div>
      </div>
    );
  }

  const isOnline = data.fleet_status === "ONLINE";

  return (
    <div className="px-6 py-5 animate-fade-in space-y-6">

      {/* ── Page header ─────────────────────────────────────────────────── */}
      <div className="flex items-start justify-between gap-4">
        <div>
          <h1 className="text-lg font-semibold text-zinc-100">Fleet Command Dashboard</h1>
          <p className="text-[13px] text-zinc-500 mt-0.5">
            Real-time topology from the cortex-mcp Fleet Commander.
          </p>
        </div>
        <div className="flex items-center gap-3 flex-shrink-0">
          {lastRefresh && (
            <span className="text-[11px] text-zinc-600">
              Updated {lastRefresh.toLocaleTimeString()}
            </span>
          )}
          <button
            onClick={fetchData}
            title="Refresh"
            className="p-1.5 rounded-md hover:bg-surface-3 text-zinc-500 hover:text-zinc-300 transition-colors"
          >
            <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6"
              strokeLinecap="round" strokeLinejoin="round">
              <path d="M2 8a6 6 0 1 0 1.5-3.9" />
              <path d="M2 4.5V8h3.5" />
            </svg>
          </button>
        </div>
      </div>

      {/* ── Stat cards row ───────────────────────────────────────────────── */}
      <div className="grid grid-cols-4 gap-3">
        <div className="flex flex-col gap-1 px-5 py-4 rounded-xl border border-border bg-surface-2">
          <span className="text-[11px] font-semibold uppercase tracking-widest text-zinc-600">Fleet Status</span>
          <div className="mt-1">
            <StatusBadge status={data.fleet_status} />
          </div>
        </div>
        <StatCard
          label="Active Nodes"
          value={data.active_nodes_count}
          sub={isOnline ? "connected to hub" : "no nodes connected"}
        />
        <StatCard
          label="Scheduled Jobs"
          value={data.schedules.length}
          sub={data.schedules.length === 0 ? "no jobs scheduled" : "cron jobs active"}
        />
        <StatCard
          label="Pipelines"
          value={data.pipelines.length}
          sub={data.pipelines.filter(p => p.status === "RUNNING").length + " running"}
        />
      </div>

      {/* ── Active nodes ─────────────────────────────────────────────────── */}
      <section>
        <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">
          Active Nodes
          <span className="ml-2 text-[11px] text-zinc-600 font-normal">({data.nodes.length})</span>
        </h2>

        {data.nodes.length === 0 ? (
          <div className="flex flex-col items-center justify-center gap-3 py-10 rounded-xl border border-dashed border-zinc-800 bg-surface-2 text-center">
            <span className="text-3xl select-none">🛰️</span>
            <p className="text-[13px] font-medium text-zinc-400">No remote nodes currently connected.</p>
            <p className="text-[12px] text-zinc-600 max-w-xs leading-relaxed">
              Run the install script on a target machine to add nodes to your fleet.
            </p>
            <code className="mt-1 text-[11px] px-3 py-1.5 rounded-md bg-zinc-900 border border-zinc-700 text-zinc-300 font-mono select-all">
              curl -fsSL …/install_remote.sh | sudo bash -s -- --hub-host &lt;this-host&gt;
            </code>
          </div>
        ) : (
          <div className="grid grid-cols-2 gap-3">
            {data.nodes.map((node) => (
              <NodeCard key={node.hostname} node={node} />
            ))}
          </div>
        )}
      </section>

      {/* ── Active mirrors ───────────────────────────────────────────────── */}
      <section>
        <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">
          Active Mirror Links
          <span className="ml-2 text-[11px] text-zinc-600 font-normal">({data.active_mirrors.length})</span>
        </h2>

        {data.active_mirrors.length === 0 ? (
          <div className="flex items-center gap-3 px-4 py-3 rounded-lg border border-dashed border-zinc-800 bg-surface-2 text-zinc-600 text-[12px]">
            <svg className="w-4 h-4 flex-shrink-0" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
              strokeLinecap="round" strokeLinejoin="round">
              <circle cx="8" cy="8" r="6.5" />
              <path d="M8 5v3.5M8 10.5v.5" strokeWidth="1.8" />
            </svg>
            No mirror links active. Use{" "}
            <code className="px-1 bg-zinc-800 rounded text-zinc-400 text-[10px]">cortex_fleet_link_mirror</code>
            {" "}to start real-time AST sync to a remote node.
          </div>
        ) : (
          <div className="rounded-xl border border-border overflow-hidden">
            <table className="w-full border-collapse">
              <thead>
                <tr className="border-b border-border bg-surface-3">
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">
                    Local Workspace
                  </th>
                  <th className="px-2 py-2 w-8" />
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">
                    Target Node : Path
                  </th>
                </tr>
              </thead>
              <tbody>
                {data.active_mirrors.map((mirror, i) => (
                  <MirrorRow key={mirror.local_workspace} mirror={mirror} index={i} />
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>

      {/* ── Scheduled Tasks ──────────────────────────────────────────────── */}
      <section>
        <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">
          Scheduled Tasks
          <span className="ml-2 text-[11px] text-zinc-600 font-normal">({data.schedules.length})</span>
        </h2>

        {data.schedules.length === 0 ? (
          <div className="flex items-center gap-3 px-4 py-3 rounded-lg border border-dashed border-zinc-800 bg-surface-2 text-zinc-600 text-[12px]">
            No recurring jobs scheduled. Use{" "}
            <code className="px-1 bg-zinc-800 rounded text-zinc-400 text-[10px]">cortex_fleet_schedule_task</code>
            {" "}to set up cron-based automation.
          </div>
        ) : (
          <div className="rounded-xl border border-border overflow-hidden">
            <table className="w-full border-collapse">
              <thead>
                <tr className="border-b border-border bg-surface-3">
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Job ID</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Target Node</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Tool</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Cron</th>
                </tr>
              </thead>
              <tbody>
                {data.schedules.map((job, i) => (
                  <ScheduleRow key={job.job_id} job={job} index={i} />
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>

      {/* ── Active Pipelines ─────────────────────────────────────────────── */}
      <section>
        <h2 className="text-[13px] font-semibold text-zinc-300 mb-3">
          Active Pipelines
          <span className="ml-2 text-[11px] text-zinc-600 font-normal">({data.pipelines.length})</span>
        </h2>

        {data.pipelines.length === 0 ? (
          <div className="flex items-center gap-3 px-4 py-3 rounded-lg border border-dashed border-zinc-800 bg-surface-2 text-zinc-600 text-[12px]">
            No pipelines have been run. Use{" "}
            <code className="px-1 bg-zinc-800 rounded text-zinc-400 text-[10px]">cortex_fleet_run_pipeline</code>
            {" "}to orchestrate multi-step fleet workflows.
          </div>
        ) : (
          <div className="rounded-xl border border-border overflow-hidden">
            <table className="w-full border-collapse">
              <thead>
                <tr className="border-b border-border bg-surface-3">
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Pipeline ID</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Name</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Status</th>
                  <th className="px-4 py-2 text-left text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Progress</th>
                </tr>
              </thead>
              <tbody>
                {data.pipelines.map((pipeline, i) => (
                  <PipelineRow key={pipeline.id} pipeline={pipeline} index={i} />
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>

    </div>
  );
}
