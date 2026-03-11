import { useState, useEffect } from "react";
import { Outlet } from "react-router-dom";
import Sidebar from "./Sidebar";

// ─────────────────────────────────────────────────────────────────────────────
// Sync-status pill (reads AppState via Tauri invoke, falls back to true)
// ─────────────────────────────────────────────────────────────────────────────

function SyncBadge() {
  const [syncing, setSyncing] = useState(true);

  useEffect(() => {
    // Attempt to read live state from the Rust backend.
    // Falls back silently in dev (Vite without Tauri) or if command fails.
    async function probe() {
      try {
        const { invoke } = await import("@tauri-apps/api/core");
        const val: boolean = await invoke("is_syncing");
        setSyncing(val);
      } catch {
        // Running in plain browser / Vite dev mode — treat as syncing.
      }
    }
    probe();
    const id = setInterval(probe, 3000);
    return () => clearInterval(id);
  }, []);

  return (
    <div
      className={[
        "inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full text-[11px] font-medium select-none",
        syncing
          ? "bg-syncing-muted text-syncing ring-1 ring-syncing/25"
          : "bg-paused-muted  text-paused  ring-1 ring-paused/25",
      ].join(" ")}
    >
      <span
        className={[
          "w-1.5 h-1.5 rounded-full",
          syncing ? "bg-syncing animate-pulse-slow" : "bg-paused",
        ].join(" ")}
      />
      {syncing ? "Syncing" : "Paused"}
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Layout
// ─────────────────────────────────────────────────────────────────────────────

export default function Layout() {
  return (
    <div className="flex h-screen w-screen overflow-hidden bg-surface-0 text-white font-sans">

      {/* ── macOS drag region (top 28 px) ─────────────────────────────────── */}
      <div
        className="fixed inset-x-0 top-0 h-7 z-50 flex items-center justify-end px-4"
        data-tauri-drag-region
      >
        {/* Centre: drag hint (zero pointer-events so it doesn't block drag) */}
        <div className="absolute inset-x-0 top-0 h-7" data-tauri-drag-region />

        {/* Right: live sync status */}
        <div className="pointer-events-none ml-auto">
          <SyncBadge />
        </div>
      </div>

      {/* ── Sidebar ─────────────────────────────────────────────────────────── */}
      <Sidebar />

      {/* ── Main content ────────────────────────────────────────────────────── */}
      <main className="flex-1 flex flex-col overflow-hidden pt-7 min-w-0">
        <div className="flex-1 overflow-y-auto scrollbar-thin">
          <Outlet />
        </div>
      </main>

    </div>
  );
}

