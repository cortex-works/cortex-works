import { useEffect, useState } from "react";
import { NavLink } from "react-router-dom";

// ─────────────────────────────────────────────────────────────────────────────
// Icon micro-components (inline SVG — no icon lib dependency)
// ─────────────────────────────────────────────────────────────────────────────

const IconWork = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round">
    <rect x="2" y="3.5" width="12" height="9.5" rx="1.2" />
    <path d="M5.5 6.5l2 1.5-2 1.5M8.5 9.5h2" />
    <path d="M5 13.5l-1 1.5M11 13.5l1 1.5" />
  </svg>
);
const IconSettings = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round">
    <circle cx="8" cy="8" r="2.2" />
    <path d="M8 1.5V3M8 13v1.5M1.5 8H3M13 8h1.5M3.4 3.4l1 1M11.6 11.6l1 1M3.4 12.6l1-1M11.6 4.4l1-1" strokeWidth="1.6" />
  </svg>
);

// ─────────────────────────────────────────────────────────────────────────────
// NavItem — animated active state
// ─────────────────────────────────────────────────────────────────────────────

function NavItem({ to, icon, label }: { to: string; icon: React.ReactNode; label: string }) {
  return (
    <NavLink
      to={to}
      className={({ isActive }) =>
        [
          "group flex items-center gap-2.5 px-3 py-1.5 rounded-md text-[13px] leading-5 transition-colors duration-100 select-none",
          isActive
            ? "bg-accent-muted text-accent font-medium shadow-inner"
            : "text-zinc-400 hover:text-zinc-100 hover:bg-surface-3",
        ].join(" ")
      }
    >
      {({ isActive }) => (
        <>
          <span className={`flex-shrink-0 transition-colors ${isActive ? "text-accent" : "text-zinc-500 group-hover:text-zinc-400"}`}>
            {icon}
          </span>
          <span className="truncate">{label}</span>
          {isActive && (
            <span className="ml-auto w-1 h-4 rounded-full bg-accent opacity-60" />
          )}
        </>
      )}
    </NavLink>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Section — collapsible group
// ─────────────────────────────────────────────────────────────────────────────

function Section({ label, children, defaultOpen = true }: { label: string; children: React.ReactNode; defaultOpen?: boolean }) {
  const [open, setOpen] = useState(defaultOpen);
  return (
    <div className="mb-2">
      <button
        onClick={() => setOpen(v => !v)}
        className="flex items-center gap-1.5 w-full px-3 py-1.5 text-[10px] font-semibold uppercase tracking-widest text-zinc-600 hover:text-zinc-400 transition-colors"
      >
        {open ? "▾" : "▸"}
        {label}
      </button>
      {open && (
        <div className="mt-0.5 space-y-px">
          {children}
        </div>
      )}
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Status footer pill
// ─────────────────────────────────────────────────────────────────────────────

function StatusFooter() {
  const [syncing, setSyncing] = useState(true);

  useEffect(() => {
    let mounted = true;
    const probe = async () => {
      try {
        const { invoke } = await import("@tauri-apps/api/core");
        const val = await invoke<boolean>("is_syncing");
        if (mounted) setSyncing(val);
      } catch {
        // ignore (browser/dev mode)
      }
    };
    probe();
    const id = setInterval(probe, 4000);
    return () => {
      mounted = false;
      clearInterval(id);
    };
  }, []);

  return (
    <div className="px-4 py-3 border-t border-border flex items-center justify-between">
      <div className="flex items-center gap-1.5">
        <span className={`w-1.5 h-1.5 rounded-full ${syncing ? "bg-syncing animate-pulse-slow" : "bg-paused"}`} />
        <span className="text-[11px] text-zinc-500">{syncing ? "Syncing" : "Paused"}</span>
      </div>
      <span className="text-[10px] text-zinc-700 font-mono">v1.0.0-rc.1</span>
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Sidebar root
// ─────────────────────────────────────────────────────────────────────────────

function OrgBrand() {
  return (
    <div className="flex flex-col items-center justify-center pt-2 pb-5 relative cursor-default select-none">
      <div className="absolute top-5 w-12 h-12 bg-accent/20 blur-xl rounded-full pointer-events-none transition-all duration-700 hover:scale-150 hover:bg-accent/30" />
      <img
        src="https://github.com/cortex-works.png"
        alt="CortexWorks"
        draggable={false}
        className="w-11 h-11 rounded-[10px] shadow-lg border border-white/10 relative z-10 transition-transform hover:scale-105 duration-300"
      />
      <h1 className="mt-2.5 text-[14px] font-bold tracking-wide text-zinc-100 flex items-center gap-px">
        Cortex<span className="text-accent font-medium">Works</span>
      </h1>
      <span className="text-[9px] uppercase tracking-[0.2em] text-zinc-500 font-semibold mt-0.5">
        Agent PM
      </span>
    </div>
  );
}

export default function Sidebar({
  isOpen,
  onClose,
}: {
  isOpen: boolean;
  onClose: () => void;
}) {
  return (
    <aside
      className={[
        "w-56 shrink-0 flex flex-col h-full bg-surface-1 border-r border-border pt-2",
        "fixed inset-y-0 left-0 z-50 transform transition-transform duration-200 lg:static lg:z-auto lg:translate-x-0",
        isOpen ? "translate-x-0" : "-translate-x-full",
      ].join(" ")}
    >

      {/* ── Org Brand ──────────────────────────────────────────────────── */}
      <OrgBrand />

      {/* ── App Context / Workspace ─────────────────────────────────────── */}
      <div className="px-4 pb-3 flex items-center gap-2.5">
        <div className="w-5 h-5 rounded overflow-hidden bg-gradient-to-br from-zinc-800 to-zinc-900 flex items-center justify-center shrink-0 shadow-sm border border-border">
          <svg className="w-3 h-3 text-zinc-300" viewBox="0 0 24 24" fill="currentColor">
            <path d="M12 2L9.5 8.5 3 11l6.5 2.5L12 20l2.5-6.5L21 11l-6.5-2.5L12 2z" />
          </svg>
        </div>
        <span className="text-[12.5px] font-medium text-zinc-300 tracking-tight truncate">
          Cortex Studio
        </span>
      </div>

      {/* ── Navigation groups ────────────────────────────────────────────── */}
      <nav
        className="flex-1 overflow-y-auto px-2 space-y-1 pb-2"
        onClick={(event) => {
          const target = event.target as HTMLElement;
          if (target.closest("a")) {
            onClose();
          }
        }}
      >
        <Section label="Work">
          <NavItem to="/work" icon={<IconWork />} label="Work" />
        </Section>

        {/* ── Bottom divider + Settings ───────────────────────────────── */}
        <div className="pt-1 mt-auto border-t border-border">
          <NavItem to="/settings" icon={<IconSettings />} label="Settings" />
        </div>
      </nav>

      {/* ── Status footer ───────────────────────────────────────────────── */}
      <StatusFooter />
    </aside>
  );
}
