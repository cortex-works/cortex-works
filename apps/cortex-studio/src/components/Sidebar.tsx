import { useEffect, useState } from "react";
import { NavLink } from "react-router-dom";

// ─────────────────────────────────────────────────────────────────────────────
// Icon micro-components (inline SVG — no icon lib dependency)
// ─────────────────────────────────────────────────────────────────────────────

const IconTimeline = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
    <circle cx="8" cy="8" r="6.5" />
    <path d="M8 4.5V8l2.5 2" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
);
const IconDashboard = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
    <rect x="1.5" y="1.5" width="5.5" height="5.5" rx="1" />
    <rect x="9" y="1.5" width="5.5" height="5.5" rx="1" />
    <rect x="1.5" y="9" width="5.5" height="5.5" rx="1" />
    <rect x="9" y="9" width="5.5" height="5.5" rx="1" />
  </svg>
);
const IconBrain = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
    <path d="M5.5 3.5a2 2 0 013.2-1.6A2.2 2.2 0 0112 3.8v.3a2.3 2.3 0 011.5 2.2 2.3 2.3 0 01-.8 1.7 2.7 2.7 0 01.6 1.8A2.4 2.4 0 0111 12.2h-.4a2.2 2.2 0 01-4.1.2A2.5 2.5 0 013 10v-.4a2.6 2.6 0 01.8-1.8A2.4 2.4 0 013 6.1a2.4 2.4 0 012.5-2.4z" strokeLinecap="round" strokeLinejoin="round" />
    <path d="M8 4.5v7M6.2 6.2L8 7.4l1.8-1.2M6.4 9.4L8 8.4l1.6 1" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
);
const IconDevice = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
    <rect x="2" y="3" width="12" height="8" rx="1.5" />
    <path d="M5.5 14h5M8 11v3" strokeLinecap="round" />
  </svg>
);
const IconChat = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
    <path d="M4.5 13.5L2 15v-4.5A6.5 6.5 0 118 14.5c-1.2 0-2.3-.3-3.4-.8" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
);
const IconCog = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round">
    <circle cx="8" cy="8" r="2.2" />
    <path d="M8 1.5V3M8 13v1.5M1.5 8H3M13 8h1.5M3.4 3.4l1 1M11.6 11.6l1 1M3.4 12.6l1-1M11.6 4.4l1-1" strokeWidth="1.6" />
  </svg>
);
const IconRules = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
    <path d="M3 4h10M3 8h7M3 12h4" strokeLinecap="round" />
  </svg>
);
const IconChart = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
    <path d="M2 13l4-5 3 3 3-6 2 2" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
);
const IconTransfer = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round">
    <path d="M2 5h10M9 2.5l2.5 2.5L9 7.5" />
    <path d="M14 11H4M7 8.5L4.5 11 7 13.5" />
  </svg>
);
const IconDatabase = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round">
    <ellipse cx="8" cy="4.5" rx="5.5" ry="2" />
    <path d="M2.5 4.5v3c0 1.1 2.46 2 5.5 2s5.5-.9 5.5-2v-3" />
    <path d="M2.5 7.5v3c0 1.1 2.46 2 5.5 2s5.5-.9 5.5-2v-3" />
  </svg>
);
const IconAstOverview = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round">
    <path d="M8 2l1.1 3 3 .1-2.4 1.8.9 3L8 8.2l-2.6 1.7.9-3L3.9 5.1l3-.1L8 2z" />
    <path d="M3 13h10" />
  </svg>
);
const IconAstManager = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round">
    <circle cx="8" cy="3" r="1.5" />
    <circle cx="3" cy="12" r="1.5" />
    <circle cx="13" cy="12" r="1.5" />
    <path d="M8 4.5v3.5L3 10.5M8 8l5 2.5" />
  </svg>
);
const IconChronos = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round">
    <circle cx="8" cy="8" r="5.5" />
    <path d="M8 4.5V8l2 1.5M3.5 2.8l1.4 1.1M12.5 2.8l-1.4 1.1" />
  </svg>
);
const IconCodebaseSync = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round">
    <path d="M1.5 4.5h5l1.5 2H14.5v5.5h-13V4.5z" />
    <path d="M10 9.5l1.5 1.5L13 9.5" />
    <path d="M11.5 11V8" />
  </svg>
);
const IconSettings = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round">
    <circle cx="8" cy="8" r="2.2" />
    <path d="M8 1.5V3M8 13v1.5M1.5 8H3M13 8h1.5M3.4 3.4l1 1M11.6 11.6l1 1M3.4 12.6l1-1M11.6 4.4l1-1" strokeWidth="1.6" />
  </svg>
);
const IconIdeSync = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round">
    <rect x="1.5" y="2.5" width="5.5" height="5.5" rx="1" />
    <rect x="9" y="2.5" width="5.5" height="5.5" rx="1" />
    <rect x="1.5" y="10" width="5.5" height="3.5" rx="1" />
    <path d="M9 11.75h5.5M12 10.25l2.5 1.5-2.5 1.5" />
  </svg>
);
const IconCodeIndex = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round">
    <path d="M2 4h12M2 8h8M2 12h5" />
    <circle cx="13" cy="11.5" r="2" />
    <path d="M14.4 13l1.1 1" strokeWidth="1.6" />
  </svg>
);
const IconFleet = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round">
    <circle cx="8" cy="8" r="2" />
    <circle cx="2.5" cy="3.5" r="1.5" />
    <circle cx="13.5" cy="3.5" r="1.5" />
    <circle cx="2.5" cy="12.5" r="1.5" />
    <circle cx="13.5" cy="12.5" r="1.5" />
    <path d="M4 3.5h8M4 12.5h8M2.5 5v6M13.5 5v6M6.2 6.4l-2.2-1.4M9.8 6.4l2.2-1.4M6.2 9.6l-2.2 1.4M9.8 9.6l2.2 1.4" />
  </svg>
);
const IconWork = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"
    strokeLinecap="round" strokeLinejoin="round">
    <rect x="2" y="3.5" width="12" height="9.5" rx="1.2" />
    <path d="M5.5 6.5l2 1.5-2 1.5M8.5 9.5h2" />
    <path d="M5 13.5l-1 1.5M11 13.5l1 1.5" />
  </svg>
);
const IconChevron = ({ open }: { open: boolean }) => (
  <svg
    className={`w-3 h-3 flex-shrink-0 transition-transform duration-200 ${open ? "rotate-90" : ""}`}
    viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.8"
  >
    <path d="M4.5 2.5l3 3.5-3 3.5" strokeLinecap="round" strokeLinejoin="round" />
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
        <IconChevron open={open} />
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
// WorkspaceBadge — single local workspace status card
// ─────────────────────────────────────────────────────────────────────────────

function WorkspaceBadge() {
  return (
    <div className="px-3 mb-4">
      <div className="w-full flex items-center gap-2.5 px-3 py-2 rounded-lg border border-border bg-surface-2">
        <span className="text-base leading-none flex-shrink-0">🏠</span>
        <div className="flex flex-col items-start min-w-0 flex-1">
          <span className="text-[13px] font-medium leading-4 text-zinc-200 truncate">Local Workspace</span>
          <span className="text-[10px] text-zinc-500 leading-3 mt-0.5">This machine</span>
        </div>
      </div>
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
// ProjectsPanel — live list of known_projects from cortex-db
// ─────────────────────────────────────────────────────────────────────────────

interface ProjectEntry {
  path: string;
  name: string;
  is_manual: boolean;
  last_scanned_at: string;
}

const IconFolder = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M1.5 12.5V5a1 1 0 011-1h4l1.5 2H13a1 1 0 011 1v5.5a1 1 0 01-1 1h-10a1 1 0 01-1-1z" />
  </svg>
);

function ProjectsPanel() {
  const [projects, setProjects] = useState<ProjectEntry[]>([]);
  const [error, setError] = useState(false);

  useEffect(() => {
    let mounted = true;
    async function loadProjects() {
      try {
        const { invoke } = await import("@tauri-apps/api/core");
        const res = await invoke<{ count: number; projects: ProjectEntry[] }>("get_project_map");
        if (mounted) {
          setProjects(res.projects ?? []);
        }
      } catch {
        if (mounted) {
          setError(true);
        }
      }
    }

    void loadProjects();

    return () => {
      mounted = false;
    };
  }, []);

  if (error || projects.length === 0) return null;

  return (
    <Section label={`Projects (${projects.length})`} defaultOpen={false}>
      {projects.map((p) => (
        <div
          key={p.path}
          title={p.path}
          className="flex items-center gap-2 px-3 py-1.5 rounded-md text-[12px] text-zinc-400 hover:text-zinc-200 hover:bg-surface-3 transition-colors cursor-default select-none"
        >
          <span className="flex-shrink-0 text-[11px] leading-none">
            {p.is_manual ? "📌" : "◦"}
          </span>
          <span className="truncate flex-1">{p.name}</span>
          {p.is_manual && (
            <span className="text-[9px] px-1 py-px rounded bg-accent/10 text-accent border border-accent/20 font-semibold tracking-wide">PIN</span>
          )}
        </div>
      ))}
    </Section>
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
        Ecosystem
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

      {/* ── Mode switcher ───────────────────────────────────────────────── */}
      <WorkspaceBadge />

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
        <Section label="Cortex Memory">
          <NavItem to="/dashboard" icon={<IconDashboard />} label="Analytics" />
          <NavItem to="/brain" icon={<IconBrain />} label="Brain" />
          <NavItem to="/timeline" icon={<IconTimeline />} label="Timeline" />
          <NavItem to="/topics" icon={<IconChat />} label="Conversations" />
          <NavItem to="/device" icon={<IconDevice />} label="By Device" />
        </Section>

        {/* ── Live project map from cortex-db ──────────────────────── */}
        <ProjectsPanel />

        <Section label="Data">
          <NavItem to="/projects" icon={<IconFolder />} label="Project Map" />
          <NavItem to="/codebases" icon={<IconDatabase />} label="Codebase Manager" />
          <NavItem to="/import-export" icon={<IconTransfer />} label="Import / Export" />
        </Section>

        <Section label="AST Orchestration">
          <NavItem to="/ast/overview" icon={<IconAstOverview />} label="Overview" />
          <NavItem to="/ast/manager" icon={<IconAstManager />} label="AST Manager" />
          <NavItem to="/chronos" icon={<IconChronos />} label="Time Machine" />
          <NavItem to="/ast/codebase-sync" icon={<IconCodebaseSync />} label="Codebase Sync" />
          <NavItem to="/ast/rules" icon={<IconRules />} label="Rules Engine" />
          <NavItem to="/tool-stats" icon={<IconChart />} label="Tool Stats" />
          <NavItem to="/code-index" icon={<IconCodeIndex />} label="Code Index" />
        </Section>

        <Section label="Work">
          <NavItem to="/work" icon={<IconWork />} label="Work" />
        </Section>

        <Section label="Fleet">
          <NavItem to="/fleet" icon={<IconFleet />} label="Command Dashboard" />
        </Section>

        <Section label="Prompt Workspace">
          <NavItem to="/chat" icon={<IconChat />} label="Manual Chat" />
          <NavItem to="/chat/settings" icon={<IconCog />} label="Chat Settings" />
        </Section>

        {/* ── Bottom divider + Settings ───────────────────────────────── */}
        <div className="pt-1 mt-auto border-t border-border">
          <NavItem to="/settings" icon={<IconSettings />} label="Settings" />
          <NavItem to="/ide-settings" icon={<IconIdeSync />} label="IDE Sync" />
        </div>
      </nav>

      {/* ── Status footer ───────────────────────────────────────────────── */}
      <StatusFooter />
    </aside>
  );
}
