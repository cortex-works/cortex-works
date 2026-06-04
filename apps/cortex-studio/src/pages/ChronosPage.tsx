import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type CortexSyncEventDetail = {
  type: string;
  tag?: string | null;
  namespace?: string | null;
};

interface ChronosCheckpoint {
  id: string;
  namespace: string;
  tag: string;
  file_path: string;
  symbol_name: string;
  created_at: string;
}

function formatCreatedAt(value: string): string {
  if (!value) {
    return "unknown";
  }

  const numeric = Number(value);
  if (Number.isFinite(numeric) && numeric > 0) {
    const ms = numeric > 10_000_000_000 ? numeric : numeric * 1000;
    return new Date(ms).toLocaleString();
  }

  const parsed = Date.parse(value);
  if (!Number.isNaN(parsed)) {
    return new Date(parsed).toLocaleString();
  }

  return value;
}

async function copyText(text: string) {
  if (navigator.clipboard?.writeText) {
    await navigator.clipboard.writeText(text);
    return;
  }

  const area = document.createElement("textarea");
  area.value = text;
  area.style.position = "fixed";
  area.style.opacity = "0";
  document.body.appendChild(area);
  area.focus();
  area.select();
  document.execCommand("copy");
  document.body.removeChild(area);
}

export default function ChronosPage() {
  const [entries, setEntries] = useState<ChronosCheckpoint[]>([]);
  const [namespaceInput, setNamespaceInput] = useState("");
  const [activeNamespace, setActiveNamespace] = useState("");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [copiedTag, setCopiedTag] = useState<string | null>(null);
  const [refreshNonce, setRefreshNonce] = useState(0);

  useEffect(() => {
    const onSyncEvent = (event: Event) => {
      const detail = (event as CustomEvent<CortexSyncEventDetail>).detail;
      if (detail?.type === "chronos_checkpoint_created") {
        setRefreshNonce((current) => current + 1);
      }
    };

    window.addEventListener("cortex-sync-event", onSyncEvent as EventListener);
    return () => {
      window.removeEventListener("cortex-sync-event", onSyncEvent as EventListener);
    };
  }, []);

  useEffect(() => {
    let cancelled = false;

    async function load() {
      setLoading(true);
      setError(null);
      try {
        const rows = await invoke<ChronosCheckpoint[]>("get_chronos_checkpoints", {
          namespace: activeNamespace || null,
        });
        if (!cancelled) {
          setEntries(rows);
        }
      } catch (err) {
        if (!cancelled) {
          setEntries([]);
          setError(err instanceof Error ? err.message : String(err));
        }
      } finally {
        if (!cancelled) {
          setLoading(false);
        }
      }
    }

    load();
    return () => {
      cancelled = true;
    };
  }, [activeNamespace, refreshNonce]);

  const groups = useMemo(() => {
    const map = new Map<string, ChronosCheckpoint[]>();
    for (const entry of entries) {
      const existing = map.get(entry.tag) ?? [];
      existing.push(entry);
      map.set(entry.tag, existing);
    }
    return Array.from(map.entries()).map(([tag, checkpoints]) => ({
      tag,
      checkpoints,
      namespace: checkpoints[0]?.namespace ?? "default",
      created_at: checkpoints[0]?.created_at ?? "",
    }));
  }, [entries]);

  async function handleCopy(tag: string) {
    const command = `cortex_chronos_rollback(tag="${tag}")`;
    await copyText(command);
    setCopiedTag(tag);
    window.setTimeout(() => {
      setCopiedTag((current) => (current === tag ? null : current));
    }, 1800);
  }

  return (
    <div className="min-h-full bg-surface-0 text-zinc-100">
      <div className="border-b border-border bg-surface-1/90 backdrop-blur px-6 py-5">
        <div className="flex flex-col gap-4 lg:flex-row lg:items-end lg:justify-between">
          <div>
            <h1 className="text-xl font-semibold tracking-tight">Chronos Time Machine</h1>
            <p className="mt-1 max-w-2xl text-[13px] text-zinc-500">
              Inspect saved AST checkpoints by tag and copy rollback commands back to the agent.
            </p>
          </div>

          <div className="flex w-full max-w-xl gap-2">
            <input
              value={namespaceInput}
              onChange={(event) => setNamespaceInput(event.target.value)}
              placeholder="Filter namespace, for example auto or default"
              className="flex-1 rounded-xl border border-border bg-surface-2 px-4 py-2.5 text-[13px] text-zinc-100 placeholder:text-zinc-600 focus:border-accent/50 focus:outline-none"
            />
            <button
              type="button"
              onClick={() => setActiveNamespace(namespaceInput.trim())}
              className="rounded-xl bg-accent px-4 py-2.5 text-[13px] font-medium text-white transition hover:bg-accent/85"
            >
              Filter
            </button>
            <button
              type="button"
              onClick={() => {
                setNamespaceInput("");
                setActiveNamespace("");
              }}
              className="rounded-xl border border-border bg-surface-2 px-4 py-2.5 text-[13px] text-zinc-300 transition hover:bg-surface-3"
            >
              Clear
            </button>
          </div>
        </div>
      </div>

      <div className="px-6 py-5">
        <div className="mb-4 grid gap-3 md:grid-cols-3">
          <div className="rounded-2xl border border-border bg-surface-2 px-4 py-3">
            <p className="text-[11px] uppercase tracking-[0.18em] text-zinc-500">Tag Groups</p>
            <p className="mt-2 text-2xl font-semibold text-zinc-100">{groups.length}</p>
          </div>
          <div className="rounded-2xl border border-border bg-surface-2 px-4 py-3">
            <p className="text-[11px] uppercase tracking-[0.18em] text-zinc-500">Checkpoints</p>
            <p className="mt-2 text-2xl font-semibold text-zinc-100">{entries.length}</p>
          </div>
          <div className="rounded-2xl border border-border bg-surface-2 px-4 py-3">
            <p className="text-[11px] uppercase tracking-[0.18em] text-zinc-500">Namespace</p>
            <p className="mt-2 text-lg font-semibold text-zinc-100">{activeNamespace || "all"}</p>
          </div>
        </div>

        {loading && (
          <div className="rounded-2xl border border-border bg-surface-1 px-5 py-6 text-[13px] text-zinc-500">
            Loading checkpoints...
          </div>
        )}

        {!loading && error && (
          <div className="rounded-2xl border border-red-500/20 bg-red-500/5 px-5 py-4 text-[13px] text-red-300">
            {error}
          </div>
        )}

        {!loading && !error && groups.length === 0 && (
          <div className="rounded-2xl border border-border bg-surface-1 px-5 py-8 text-center">
            <p className="text-[14px] font-medium text-zinc-200">No checkpoints found.</p>
            <p className="mt-1 text-[12px] text-zinc-500">
              Save a Chronos checkpoint first, then reopen this page to inspect rollback groups.
            </p>
          </div>
        )}

        {!loading && !error && groups.length > 0 && (
          <div className="space-y-4">
            {groups.map((group) => (
              <section key={group.tag} className="overflow-hidden rounded-2xl border border-border bg-surface-1">
                <div className="flex flex-col gap-3 border-b border-border bg-surface-2 px-5 py-4 lg:flex-row lg:items-center lg:justify-between">
                  <div>
                    <h2 className="text-[15px] font-semibold text-zinc-100">{group.tag}</h2>
                    <p className="mt-1 text-[12px] text-zinc-500">
                      namespace: {group.namespace || "default"} · created: {formatCreatedAt(group.created_at)}
                    </p>
                  </div>

                  <button
                    type="button"
                    onClick={() => handleCopy(group.tag)}
                    className="rounded-xl border border-accent/30 bg-accent/10 px-4 py-2 text-[12px] font-medium text-accent transition hover:bg-accent/15"
                  >
                    {copiedTag === group.tag ? "Copied" : "Copy Rollback Command"}
                  </button>
                </div>

                <div className="overflow-x-auto">
                  <table className="min-w-full divide-y divide-border text-left text-[12px]">
                    <thead className="bg-surface-2/70 text-zinc-500">
                      <tr>
                        <th className="px-5 py-3 font-medium">Symbol</th>
                        <th className="px-5 py-3 font-medium">File</th>
                        <th className="px-5 py-3 font-medium">Created</th>
                        <th className="px-5 py-3 font-medium">ID</th>
                      </tr>
                    </thead>
                    <tbody>
                      {group.checkpoints.map((entry) => (
                        <tr key={entry.id} className="border-t border-border/70 text-zinc-300">
                          <td className="px-5 py-3 font-medium text-zinc-100">{entry.symbol_name}</td>
                          <td className="px-5 py-3 font-mono text-[11px] text-zinc-400">{entry.file_path}</td>
                          <td className="px-5 py-3 text-zinc-400">{formatCreatedAt(entry.created_at)}</td>
                          <td className="px-5 py-3 font-mono text-[11px] text-zinc-500">{entry.id}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </section>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}