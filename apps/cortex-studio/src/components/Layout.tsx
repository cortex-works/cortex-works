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
  const [mobileSidebarOpen, setMobileSidebarOpen] = useState(false);
  const isTauriRuntime =
    typeof window !== "undefined" &&
    Boolean((window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__);

  return (
    <div className="flex h-screen w-screen overflow-hidden bg-surface-0 text-white font-sans">

      {/* ── Global drag region across the top edge ────────────────────────── */}
      {isTauriRuntime && <div className="fixed inset-x-0 top-0 h-7 z-50" data-tauri-drag-region />}

      {/* ── Status pill pinned to the screen edge ─────────────────────────── */}
      <div className="fixed top-2 right-4 z-[60] pointer-events-none">
        <SyncBadge />
      </div>

      {/* ── Mobile menu toggle ─────────────────────────────────────────────── */}
      <button
        type="button"
        onClick={() => setMobileSidebarOpen((value) => !value)}
        className="fixed left-3 top-2 z-[60] rounded-md border border-border bg-surface-2 px-2.5 py-1 text-[12px] font-medium text-zinc-200 lg:hidden"
      >
        Menu
      </button>

      {mobileSidebarOpen && (
        <button
          type="button"
          aria-label="Close sidebar overlay"
          onClick={() => setMobileSidebarOpen(false)}
          className="fixed inset-0 z-40 bg-black/45 lg:hidden"
        />
      )}

      {/* ── Sidebar ─────────────────────────────────────────────────────────── */}
      <Sidebar isOpen={mobileSidebarOpen} onClose={() => setMobileSidebarOpen(false)} />

      {/* ── Main content ────────────────────────────────────────────────────── */}
      <main className="flex-1 flex flex-col overflow-hidden pt-7 min-w-0">
        <div className="flex-1 overflow-y-auto scrollbar-thin">
          <Outlet />
        </div>
      </main>

    </div>
  );
}

