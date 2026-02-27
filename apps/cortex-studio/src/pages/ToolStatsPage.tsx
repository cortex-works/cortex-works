// Mock tool-usage statistics — Phase 2 will stream these from CortexAST.
const MOCK_STATS = [
  { tool: "cortex_code_explorer",   calls: 142, avgMs: 18 },
  { tool: "cortex_symbol_analyzer", calls: 97,  avgMs: 12 },
  { tool: "cortex_chronos",         calls: 53,  avgMs:  8 },
  { tool: "run_diagnostics",        calls: 36,  avgMs: 340 },
  { tool: "cortex_memory_retriever",calls: 29,  avgMs: 22 },
];

const MAX_CALLS = Math.max(...MOCK_STATS.map((s) => s.calls));

export default function ToolStatsPage() {
  return (
    <div className="px-6 py-5 animate-fade-in">
      <h1 className="text-lg font-semibold text-zinc-100 mb-1">Tool Stats</h1>
      <p className="text-[13px] text-zinc-500 mb-6">
        CortexAST MCP tool usage across this session. Phase 2 will stream live
        data from the daemon.
      </p>

      <div className="max-w-2xl space-y-2">
        {MOCK_STATS.map(({ tool, calls, avgMs }) => {
          const pct = Math.round((calls / MAX_CALLS) * 100);
          return (
            <div key={tool} className="rounded-lg bg-surface-2 border border-border px-4 py-3">
              <div className="flex items-center justify-between mb-2">
                <span className="text-[12px] font-mono text-zinc-300">{tool}</span>
                <div className="flex items-center gap-4 text-[11px] font-mono text-zinc-500">
                  <span>{calls} calls</span>
                  <span className="text-zinc-600">{avgMs} ms avg</span>
                </div>
              </div>
              {/* Bar */}
              <div className="h-1.5 w-full rounded-full bg-surface-4 overflow-hidden">
                <div
                  className="h-full rounded-full bg-accent/60 transition-all duration-500"
                  style={{ width: `${pct}%` }}
                />
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
