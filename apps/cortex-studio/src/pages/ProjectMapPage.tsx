import { useDeferredValue, useEffect, useMemo, useState } from "react";

const API_BASE = "http://127.0.0.1:47474";

interface GraphNode {
  id: string;
  name: string;
  path: string;
  is_manual: boolean;
  last_scanned_at?: string | null;
  group: "pinned" | "auto";
  radius: number;
}

interface GraphEdge {
  source: string;
  target: string;
  weight: number;
  relation: string;
}

interface GraphStats {
  node_count: number;
  edge_count: number;
  pinned_count: number;
}

interface ProjectGraphResponse {
  ok: boolean;
  nodes: GraphNode[];
  edges: GraphEdge[];
  stats: GraphStats;
}

interface PositionedNode extends GraphNode {
  x: number;
  y: number;
}

function relativeTime(iso?: string | null): string {
  if (!iso) return "unknown";
  const diff = Date.now() - new Date(iso).getTime();
  const mins = Math.floor(diff / 60000);
  const hours = Math.floor(diff / 3600000);
  const days = Math.floor(diff / 86400000);
  if (mins < 1) return "just now";
  if (mins < 60) return `${mins}m ago`;
  if (hours < 24) return `${hours}h ago`;
  if (days < 30) return `${days}d ago`;
  return new Date(iso).toLocaleDateString("en-US", {
    month: "short",
    day: "numeric",
    year: "numeric",
  });
}

function shortPath(path: string): string {
  const parts = path.split("/").filter(Boolean);
  if (parts.length <= 3) return path;
  return `.../${parts.slice(-3).join("/")}`;
}

function moduleKey(path: string): string {
  const parts = path.split("/").filter(Boolean);
  if (parts.length === 0) return path;
  if (parts[0].includes(":")) {
    // Windows drive path, e.g. C:/repo/app
    return parts.slice(0, Math.min(3, parts.length)).join("/");
  }
  return parts.slice(0, Math.min(2, parts.length)).join("/");
}

function computeLayout(nodes: GraphNode[], width: number, height: number): PositionedNode[] {
  if (nodes.length === 0) return [];

  const pinned = nodes.filter((node) => node.is_manual);
  const auto = nodes.filter((node) => !node.is_manual);

  const centerX = width / 2;
  const centerY = height / 2;
  const pinnedRadius = Math.max(80, Math.min(width, height) * 0.18);
  const autoRadius = Math.max(170, Math.min(width, height) * 0.35);

  const positioned: PositionedNode[] = [];

  pinned.forEach((node, index) => {
    const angle = (Math.PI * 2 * index) / Math.max(1, pinned.length);
    positioned.push({
      ...node,
      x: centerX + Math.cos(angle) * pinnedRadius,
      y: centerY + Math.sin(angle) * pinnedRadius,
    });
  });

  auto.forEach((node, index) => {
    const angle = (Math.PI * 2 * index) / Math.max(1, auto.length);
    positioned.push({
      ...node,
      x: centerX + Math.cos(angle) * autoRadius,
      y: centerY + Math.sin(angle) * autoRadius,
    });
  });

  return positioned;
}

export default function ProjectMapPage() {
  const [graph, setGraph] = useState<ProjectGraphResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const deferredQuery = useDeferredValue(query);
  const [filter, setFilter] = useState<"all" | "pinned" | "auto">("all");
  const [viewMode, setViewMode] = useState<"module" | "full">("module");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [refreshKey, setRefreshKey] = useState(0);

  useEffect(() => {
    const controller = new AbortController();
    setLoading(true);
    setError(null);

    fetch(`${API_BASE}/api/ast/project-graph`, { signal: controller.signal })
      .then(async (res) => {
        const data = (await res.json()) as ProjectGraphResponse;
        if (!res.ok || !data.ok) {
          throw new Error("Backend returned an invalid project graph response.");
        }
        setGraph(data);
      })
      .catch((err) => {
        if ((err as Error).name === "AbortError") return;
        setError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => setLoading(false));

    return () => controller.abort();
  }, [refreshKey]);

  const viewNodes = useMemo(() => {
    const nodes = graph?.nodes ?? [];
    if (viewMode === "full") return nodes;

    const map = new Map<string, GraphNode>();
    for (const node of nodes) {
      const key = moduleKey(node.path);
      const existing = map.get(key);
      if (!existing) {
        map.set(key, {
          id: `module:${key}`,
          name: key.split("/").filter(Boolean).slice(-1)[0] || key,
          path: key,
          is_manual: node.is_manual,
          last_scanned_at: node.last_scanned_at,
          group: node.is_manual ? "pinned" : "auto",
          radius: 19,
        });
      } else {
        existing.is_manual = existing.is_manual || node.is_manual;
        existing.group = existing.is_manual ? "pinned" : "auto";
      }
    }
    return [...map.values()];
  }, [graph, viewMode]);

  const filteredNodes = useMemo(() => {
    const nodes = viewNodes;
    return nodes.filter((node) => {
      const matchesFilter =
        filter === "all" || (filter === "pinned" ? node.is_manual : !node.is_manual);
      if (!matchesFilter) return false;
      if (!deferredQuery.trim()) return true;
      const q = deferredQuery.toLowerCase();
      return node.name.toLowerCase().includes(q) || node.path.toLowerCase().includes(q);
    });
  }, [viewNodes, filter, deferredQuery]);

  const filteredNodeSet = useMemo(() => new Set(filteredNodes.map((node) => node.id)), [filteredNodes]);

  const filteredEdges = useMemo(() => {
    if (viewMode === "module") return [] as GraphEdge[];
    const edges = graph?.edges ?? [];
    return edges.filter(
      (edge) => filteredNodeSet.has(edge.source) && filteredNodeSet.has(edge.target)
    ).slice(0, 1800);
  }, [graph, filteredNodeSet, viewMode]);

  const positioned = useMemo(
    () => computeLayout(filteredNodes, 940, 540),
    [filteredNodes]
  );

  const nodeMap = useMemo(() => {
    const map = new Map<string, PositionedNode>();
    positioned.forEach((node) => map.set(node.id, node));
    return map;
  }, [positioned]);

  const selectedNode = useMemo(
    () => positioned.find((node) => node.id === selectedId) ?? null,
    [positioned, selectedId]
  );

  return (
    <div className="h-full flex flex-col">
      <div className="px-6 pt-5 pb-4 border-b border-border flex items-start justify-between gap-4">
        <div>
          <h1 className="text-lg font-semibold text-zinc-100 flex items-center gap-2">
            <span>Project Graph</span>
            {!loading && (
              <span className="px-1.5 py-0.5 rounded-md bg-surface-3 text-zinc-500 text-[11px] font-mono border border-border">
                {graph?.stats.node_count ?? 0}
              </span>
            )}
          </h1>
          <p className="text-[13px] text-zinc-500 mt-0.5">
            Real-time graph from the backend project store with topology-style relationship edges.
          </p>
        </div>

        <div className="flex items-center gap-2">
          <div className="flex items-center border border-border rounded-lg overflow-hidden">
            {(["module", "full"] as const).map((mode) => (
              <button
                key={mode}
                onClick={() => setViewMode(mode)}
                className={[
                  "px-2.5 py-1.5 text-[11px] font-medium capitalize transition",
                  viewMode === mode
                    ? "bg-accent/20 text-accent"
                    : "text-zinc-500 hover:text-zinc-300 hover:bg-surface-3",
                ].join(" ")}
              >
                {mode}
              </button>
            ))}
          </div>
          {!loading && graph && (
            <>
              <div className="px-2.5 py-1.5 rounded-lg bg-accent/10 border border-accent/20 text-[12px] text-accent">
                {graph.stats.pinned_count} pinned
              </div>
              <div className="px-2.5 py-1.5 rounded-lg bg-surface-3 border border-border text-[12px] text-zinc-400">
                {graph.stats.edge_count} edges
              </div>
            </>
          )}
          <button
            onClick={() => setRefreshKey((k) => k + 1)}
            disabled={loading}
            title="Refresh graph"
            className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg border border-border text-[12px] text-zinc-400 hover:text-zinc-200 hover:bg-surface-3 disabled:opacity-40 transition-colors"
          >
            <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" className={`w-3.5 h-3.5 ${loading ? "animate-spin" : ""}`}>
              <path d="M13.5 8a5.5 5.5 0 1 1-1.1-3.3" strokeLinecap="round" />
              <path d="M13.5 3v2.5H11" strokeLinecap="round" strokeLinejoin="round" />
            </svg>
            Refresh
          </button>
        </div>
      </div>

      <div className="px-6 py-3 border-b border-border flex items-center gap-3">
        <div className="flex items-center border border-border rounded-lg overflow-hidden">
          {(["all", "pinned", "auto"] as const).map((value) => (
            <button
              key={value}
              onClick={() => setFilter(value)}
              className={[
                "px-3 py-1.5 text-[11px] font-medium capitalize transition",
                filter === value
                  ? "bg-accent/20 text-accent"
                  : "text-zinc-500 hover:text-zinc-300 hover:bg-surface-3",
              ].join(" ")}
            >
              {value}
            </button>
          ))}
        </div>

        <div className="relative flex-1 max-w-sm">
          <svg
            className="absolute left-2.5 top-1/2 -translate-y-1/2 w-3.5 h-3.5 text-zinc-600"
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.5"
          >
            <circle cx="7" cy="7" r="4.5" />
            <path d="M11 11l3 3" strokeLinecap="round" />
          </svg>
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Search project or path"
            className="w-full pl-8 pr-3 py-1.5 rounded-lg bg-surface-2 border border-border text-[13px] text-zinc-200 placeholder-zinc-600 focus:outline-none focus:border-accent/50 transition"
          />
        </div>
      </div>

      <div className="flex-1 grid grid-cols-[1fr_300px] gap-0 min-h-0">
        <div className="relative overflow-auto border-r border-border bg-surface-1">
          {loading && (
            <div className="h-full flex items-center justify-center text-zinc-500 text-sm">
              Loading project graph...
            </div>
          )}

          {!loading && error && (
            <div className="h-full flex items-center justify-center text-red-400 text-sm px-6 text-center">
              {error}
            </div>
          )}

          {!loading && !error && positioned.length === 0 && (
            <div className="h-full flex items-center justify-center text-zinc-500 text-sm">
              No graph nodes available for this filter.
            </div>
          )}

          {!loading && !error && positioned.length > 0 && (
            <svg viewBox="0 0 940 540" className="w-full min-w-[700px] h-[560px]">
              <defs>
                <radialGradient id="graph-bg" cx="50%" cy="50%" r="70%">
                  <stop offset="0%" stopColor="rgba(120,180,255,0.08)" />
                  <stop offset="100%" stopColor="rgba(0,0,0,0)" />
                </radialGradient>
              </defs>

              <rect x="0" y="0" width="940" height="540" fill="url(#graph-bg)" />

              {filteredEdges.map((edge, index) => {
                const from = nodeMap.get(edge.source);
                const to = nodeMap.get(edge.target);
                if (!from || !to) return null;
                return (
                  <line
                    key={`${edge.source}-${edge.target}-${index}`}
                    x1={from.x}
                    y1={from.y}
                    x2={to.x}
                    y2={to.y}
                    stroke="rgba(148,163,184,0.35)"
                    strokeWidth={Math.max(1, edge.weight * 2.5)}
                  />
                );
              })}

              {positioned.map((node) => {
                const selected = selectedId === node.id;
                return (
                  <g
                    key={node.id}
                    transform={`translate(${node.x}, ${node.y})`}
                    className="cursor-pointer"
                    onClick={() => setSelectedId(node.id)}
                  >
                    <circle
                      r={node.radius + (selected ? 6 : 0)}
                      fill={selected ? "rgba(56,189,248,0.22)" : "rgba(17,24,39,0.3)"}
                    />
                    <circle
                      r={node.radius}
                      fill={node.is_manual ? "rgba(124,106,247,0.45)" : "rgba(56,189,248,0.28)"}
                      stroke={selected ? "#67e8f9" : node.is_manual ? "#a78bfa" : "#7dd3fc"}
                      strokeWidth={selected ? 3 : 2}
                    />
                    <text
                      y={4}
                      textAnchor="middle"
                      className="fill-zinc-100 text-[11px] font-semibold"
                      style={{ pointerEvents: "none" }}
                    >
                      {node.name.length > 12 ? `${node.name.slice(0, 12)}...` : node.name}
                    </text>
                  </g>
                );
              })}
            </svg>
          )}
        </div>

        <aside className="p-4 overflow-y-auto bg-surface-2">
          <h2 className="text-[12px] uppercase tracking-widest text-zinc-500 font-semibold mb-3">
            Node Inspector
          </h2>

          {!selectedNode && (
            <p className="text-[12px] text-zinc-500 leading-relaxed">
              Select a node in the graph to inspect path, type, and scan recency.
            </p>
          )}

          {selectedNode && (
            <div className="space-y-3">
              <div className="rounded-lg border border-border bg-surface-1 p-3">
                <p className="text-[13px] text-zinc-100 font-semibold">{selectedNode.name}</p>
                <p className="text-[11px] text-zinc-500 mt-0.5 font-mono" title={selectedNode.path}>
                  {shortPath(selectedNode.path)}
                </p>
              </div>

              <div className="rounded-lg border border-border bg-surface-1 p-3 space-y-1.5 text-[12px]">
                <p className="text-zinc-400">
                  Type: {selectedNode.is_manual ? "Pinned" : "Auto"}
                </p>
                <p className="text-zinc-400">Last scan: {relativeTime(selectedNode.last_scanned_at)}</p>
                <p className="text-zinc-400">Radius: {selectedNode.radius}</p>
              </div>

              <button
                onClick={() => setSelectedId(null)}
                className="w-full text-[12px] px-3 py-2 rounded-lg border border-border text-zinc-400 hover:text-zinc-200 hover:bg-surface-3 transition-colors"
              >
                Clear Selection
              </button>
            </div>
          )}
        </aside>
      </div>
    </div>
  );
}
