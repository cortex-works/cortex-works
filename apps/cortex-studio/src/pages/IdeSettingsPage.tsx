import { useCallback, useEffect, useRef, useState } from "react";

// ──────────────────────────────────────────────────────────────────────────────
// Constants
// ──────────────────────────────────────────────────────────────────────────────

const API = "http://127.0.0.1:47474";

const ALL_IDES = ["vscode", "cursor", "windsurf", "trae"] as const;
type IdeId = typeof ALL_IDES[number];

const IDE_META: Record<IdeId, { label: string; color: string; dot: string }> = {
    vscode: { label: "VS Code", color: "from-blue-500/20 to-blue-600/5", dot: "bg-blue-400" },
    cursor: { label: "Cursor", color: "from-violet-500/20 to-violet-600/5", dot: "bg-violet-400" },
    windsurf: { label: "Windsurf", color: "from-cyan-500/20 to-cyan-600/5", dot: "bg-cyan-400" },
    trae: { label: "Trae", color: "from-emerald-500/20 to-emerald-600/5", dot: "bg-emerald-400" },
};

// ──────────────────────────────────────────────────────────────────────────────
// Types
// ──────────────────────────────────────────────────────────────────────────────

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type JsonValue = boolean | number | string | null | Record<string, any> | JsonValue[];

interface IdeSettingsResult {
    ide: string;
    found: boolean;
    settings: Record<string, JsonValue>;
}

interface ReadSettingsResponse {
    results: IdeSettingsResult[];
}

/** The full settings form state */
interface IdeSettingsForm {
    // AI Sync
    "editor.inlineSuggest.enabled": boolean;
    "editor.formatOnSave": boolean;
    "files.autoSave": "off" | "afterDelay" | "onFocusChange" | "onWindowChange";
    // Visual
    "workbench.colorTheme": string;
    "editor.fontSize": number;
    "editor.minimap.enabled": boolean;
    "editor.lineNumbers": "on" | "off" | "relative";
    "editor.fontLigatures": boolean;
    // Formatting
    "editor.tabSize": 2 | 4 | 8;
    "files.insertFinalNewline": boolean;
    "editor.renderWhitespace": "none" | "boundary" | "all";
    // Terminal
    "terminal.integrated.fontSize": number;
    "terminal.integrated.cursorStyle": "block" | "line" | "underline";
    // System
    "telemetry.telemetryLevel": "off" | "error" | "all";
    "workbench.sideBar.location": "left" | "right";
}

const DEFAULT_FORM: IdeSettingsForm = {
    "editor.inlineSuggest.enabled": true,
    "editor.formatOnSave": false,
    "files.autoSave": "afterDelay",
    "workbench.colorTheme": "Default Dark Modern",
    "editor.fontSize": 14,
    "editor.minimap.enabled": true,
    "editor.lineNumbers": "on",
    "editor.fontLigatures": false,
    "editor.tabSize": 2,
    "files.insertFinalNewline": true,
    "editor.renderWhitespace": "boundary",
    "terminal.integrated.fontSize": 12,
    "terminal.integrated.cursorStyle": "block",
    "telemetry.telemetryLevel": "off",
    "workbench.sideBar.location": "left",
};

// ──────────────────────────────────────────────────────────────────────────────
// Icon micro-components
// ──────────────────────────────────────────────────────────────────────────────

const IconSparkle = () => (
    <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor"
        strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
        <path d="M8 1v14M1 8h14M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6" />
    </svg>
);

const IconEye = () => (
    <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor"
        strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
        <path d="M1 8s2.5-5 7-5 7 5 7 5-2.5 5-7 5-7-5-7-5z" />
        <circle cx="8" cy="8" r="2" />
    </svg>
);

const IconCode = () => (
    <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor"
        strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
        <path d="M5 4l-4 4 4 4M11 4l4 4-4 4" />
    </svg>
);

const IconTerminal = () => (
    <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor"
        strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
        <rect x="1.5" y="2.5" width="13" height="11" rx="1.5" />
        <path d="M4.5 6l2 2-2 2M8.5 10h3" />
    </svg>
);

const IconCog = () => (
    <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor"
        strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
        <circle cx="8" cy="8" r="2.5" />
        <path d="M8 1v1.5M8 13.5V15M1 8h1.5M13.5 8H15M3.1 3.1l1 1M11.9 11.9l1 1M3.1 12.9l1-1M11.9 4.1l1-1" />
    </svg>
);

const IconPush = () => (
    <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor"
        strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
        <path d="M8 12V4M4 7l4-4 4 4" />
        <path d="M2.5 14h11" />
    </svg>
);

const IconRefresh = ({ spin = false }: { spin?: boolean }) => (
    <svg className={`w-3.5 h-3.5 ${spin ? "animate-spin" : ""}`} viewBox="0 0 16 16"
        fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
        <path d="M1.5 8a6.5 6.5 0 1 0 1.9-4.6L1.5 5.5" />
        <path d="M1.5 2.5v3h3" />
    </svg>
);

const IconCheck = () => (
    <svg className="w-3.5 h-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor"
        strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
        <path d="M2.5 8.5l3.5 3.5 7-7" />
    </svg>
);

// ──────────────────────────────────────────────────────────────────────────────
// Reusable UI primitives
// ──────────────────────────────────────────────────────────────────────────────

function Toggle({ id, checked, onChange }: { id?: string; checked: boolean; onChange: (v: boolean) => void }) {
    return (
        <button id={id} role="switch" aria-checked={checked}
            onClick={() => onChange(!checked)}
            className={[
                "relative inline-flex h-5 w-9 shrink-0 cursor-pointer rounded-full",
                "border-2 border-transparent transition-colors duration-200 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent/60",
                checked ? "bg-accent" : "bg-zinc-700",
            ].join(" ")}
        >
            <span className={[
                "pointer-events-none inline-block h-4 w-4 rounded-full bg-white shadow",
                "transform transition-transform duration-200",
                checked ? "translate-x-4" : "translate-x-0",
            ].join(" ")} />
        </button>
    );
}

function Select<T extends string>({ id, value, options, onChange }: {
    id?: string;
    value: T;
    options: { value: T; label: string }[];
    onChange: (v: T) => void;
}) {
    return (
        <select id={id} value={value}
            onChange={e => onChange(e.target.value as T)}
            className="h-8 px-2.5 rounded-md bg-surface-3 border border-border text-[12px] text-zinc-300
        focus:outline-none focus:ring-1 focus:ring-accent/50 cursor-pointer appearance-none pr-7
        bg-[url('data:image/svg+xml;base64,PHN2ZyB3aWR0aD0iMTIiIGhlaWdodD0iOCIgdmlld0JveD0iMCAwIDEyIDgiIGZpbGw9Im5vbmUiIHhtbG5zPSJodHRwOi8vd3d3LnczLm9yZy8yMDAwL3N2ZyI+PHBhdGggZD0iTTEgMWw1IDUgNS01IiBzdHJva2U9IiM3MTcxN2IiIHN0cm9rZS13aWR0aD0iMS41IiBzdHJva2UtbGluZWNhcD0icm91bmQiIHN0cm9rZS1saW5lam9pbj0icm91bmQiLz48L3N2Zz4=')] bg-no-repeat bg-[center_right_8px]"
        >
            {options.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}
        </select>
    );
}

function NumberStepper({ id, value, min, max, onChange }: {
    id?: string;
    value: number;
    min: number;
    max: number;
    onChange: (v: number) => void;
}) {
    return (
        <div className="flex items-center gap-1">
            <button id={`${id}-dec`}
                onClick={() => onChange(Math.max(min, value - 1))}
                className="w-7 h-7 rounded-md bg-surface-3 border border-border text-zinc-400
          hover:text-zinc-100 hover:border-zinc-500 transition-colors text-base leading-none flex items-center justify-center"
                aria-label="decrease"
            >−</button>
            <span id={id} className="w-8 text-center text-[13px] font-mono text-zinc-200">{value}</span>
            <button id={`${id}-inc`}
                onClick={() => onChange(Math.min(max, value + 1))}
                className="w-7 h-7 rounded-md bg-surface-3 border border-border text-zinc-400
          hover:text-zinc-100 hover:border-zinc-500 transition-colors text-base leading-none flex items-center justify-center"
                aria-label="increase"
            >+</button>
        </div>
    );
}

function SettingRow({ label, note, children }: {
    label: string;
    note?: string;
    children: React.ReactNode;
}) {
    return (
        <div className="flex items-center justify-between gap-6 py-3.5 border-b border-border last:border-0">
            <div className="flex flex-col gap-0.5 min-w-0">
                <span className="text-[13px] font-medium text-zinc-200">{label}</span>
                {note && <span className="text-[11px] text-zinc-600 leading-relaxed">{note}</span>}
            </div>
            <div className="shrink-0">{children}</div>
        </div>
    );
}

function Section({ icon, title, children }: {
    icon: React.ReactNode;
    title: string;
    children: React.ReactNode;
}) {
    return (
        <div className="rounded-xl bg-surface-2 border border-border px-5 py-4">
            <div className="flex items-center gap-2 mb-1 pb-3 border-b border-border">
                <span className="text-accent">{icon}</span>
                <h2 className="text-[13px] font-semibold uppercase tracking-widest text-zinc-400">{title}</h2>
            </div>
            <div>{children}</div>
        </div>
    );
}

// ──────────────────────────────────────────────────────────────────────────────
// IDE target selector
// ──────────────────────────────────────────────────────────────────────────────

function IdeTargetSelector({
    targets,
    onChange,
    availability,
}: {
    targets: Set<IdeId>;
    onChange: (t: Set<IdeId>) => void;
    availability: Record<string, boolean>;
}) {
    const toggle = (ide: IdeId) => {
        const next = new Set(targets);
        next.has(ide) ? next.delete(ide) : next.add(ide);
        onChange(next);
    };

    return (
        <div className="flex flex-wrap gap-2">
            {ALL_IDES.map(ide => {
                const meta = IDE_META[ide];
                const active = targets.has(ide);
                const found = availability[ide] ?? false;
                return (
                    <button
                        key={ide}
                        id={`ide-target-${ide}`}
                        onClick={() => toggle(ide)}
                        title={found ? undefined : "settings.json not found"}
                        className={[
                            "flex items-center gap-2 px-3 py-1.5 rounded-full border text-[12px] font-medium transition-all duration-150",
                            active
                                ? "border-accent bg-accent/10 text-accent shadow-sm"
                                : "border-border bg-surface-3 text-zinc-500 hover:text-zinc-300 hover:border-zinc-500",
                        ].join(" ")}
                    >
                        <span className={`w-1.5 h-1.5 rounded-full ${found ? meta.dot : "bg-zinc-600"}`} />
                        {meta.label}
                        {!found && <span className="text-[10px] text-zinc-600 ml-0.5">(not found)</span>}
                    </button>
                );
            })}
        </div>
    );
}

// ──────────────────────────────────────────────────────────────────────────────
// Push result toast
// ──────────────────────────────────────────────────────────────────────────────

interface PushResult { ide: string; ok: boolean; error: string }

function PushResultBar({ results, onDismiss }: { results: PushResult[]; onDismiss: () => void }) {
    const allOk = results.every(r => r.ok);
    return (
        <div className={[
            "flex items-start justify-between gap-3 px-4 py-3 rounded-xl border text-[12px]",
            allOk
                ? "bg-emerald-500/10 border-emerald-500/30 text-emerald-300"
                : "bg-amber-500/10  border-amber-500/30  text-amber-300",
        ].join(" ")}>
            <div className="flex flex-col gap-1">
                {results.map(r => (
                    <span key={r.ide}>
                        {r.ok ? "✅" : "⚠️"} {IDE_META[r.ide as IdeId]?.label ?? r.ide}
                        {!r.ok && r.error && <span className="text-zinc-500 ml-2 text-[11px]">{r.error}</span>}
                    </span>
                ))}
            </div>
            <button onClick={onDismiss} className="text-zinc-500 hover:text-zinc-300 shrink-0 mt-0.5">✕</button>
        </div>
    );
}

// ──────────────────────────────────────────────────────────────────────────────
// Read-from IDE picker
// ──────────────────────────────────────────────────────────────────────────────

function HydratePicker({
    availability,
    onHydrate,
}: {
    availability: Record<string, boolean>;
    onHydrate: (ide: IdeId) => void;
}) {
    return (
        <div className="flex items-center gap-2 flex-wrap">
            <span className="text-[11px] text-zinc-600 mr-1">Read from:</span>
            {ALL_IDES.filter(ide => availability[ide]).map(ide => (
                <button key={ide} id={`hydrate-${ide}`}
                    onClick={() => onHydrate(ide)}
                    className="px-2.5 py-1 text-[11px] rounded-md bg-surface-3 border border-border
            text-zinc-400 hover:text-zinc-200 hover:border-zinc-500 transition-colors"
                >
                    {IDE_META[ide].label}
                </button>
            ))}
        </div>
    );
}

// ──────────────────────────────────────────────────────────────────────────────
// Main page
// ──────────────────────────────────────────────────────────────────────────────

export default function IdeSettingsPage() {
    const [form, setForm] = useState<IdeSettingsForm>(DEFAULT_FORM);
    const [targets, setTargets] = useState<Set<IdeId>>(new Set(["cursor"] as IdeId[]));
    const [availability, setAvailability] = useState<Record<string, boolean>>({});
    const [loading, setLoading] = useState(true);
    const [pushing, setPushing] = useState(false);
    const [pushResults, setPushResults] = useState<PushResult[] | null>(null);
    const dismissTimer = useRef<ReturnType<typeof setTimeout>>();

    const set = <K extends keyof IdeSettingsForm>(key: K, val: IdeSettingsForm[K]) =>
        setForm(f => ({ ...f, [key]: val }));

    // ── Load current IDE settings ───────────────────────────────────────────────

    const loadSettings = useCallback(async () => {
        setLoading(true);
        try {
            const res = await fetch(`${API}/api/ide-settings/read`);
            const data = await res.json() as ReadSettingsResponse;

            const avail: Record<string, boolean> = {};
            data.results.forEach(r => { avail[r.ide] = r.found; });
            setAvailability(avail);
        } catch {
            // Daemon offline — still show page with defaults
        } finally {
            setLoading(false);
        }
    }, []);

    useEffect(() => { loadSettings(); }, [loadSettings]);

    // ── Hydrate form from a specific IDE ───────────────────────────────────────

    const hydrateFrom = useCallback(async (ide: IdeId) => {
        try {
            const res = await fetch(`${API}/api/ide-settings/read`);
            const data = await res.json() as ReadSettingsResponse;
            const result = data.results.find(r => r.ide === ide);
            if (!result?.settings) return;

            setForm(prev => {
                const next = { ...prev };
                const s = result.settings;
                // Apply only known keys
                if (typeof s["editor.inlineSuggest.enabled"] === "boolean") next["editor.inlineSuggest.enabled"] = s["editor.inlineSuggest.enabled"] as boolean;
                if (typeof s["editor.formatOnSave"] === "boolean") next["editor.formatOnSave"] = s["editor.formatOnSave"] as boolean;
                if (typeof s["files.autoSave"] === "string") next["files.autoSave"] = s["files.autoSave"] as IdeSettingsForm["files.autoSave"];
                if (typeof s["workbench.colorTheme"] === "string") next["workbench.colorTheme"] = s["workbench.colorTheme"] as string;
                if (typeof s["editor.fontSize"] === "number") next["editor.fontSize"] = s["editor.fontSize"] as number;
                if (typeof s["editor.minimap.enabled"] === "boolean") next["editor.minimap.enabled"] = s["editor.minimap.enabled"] as boolean;
                if (typeof s["editor.lineNumbers"] === "string") next["editor.lineNumbers"] = s["editor.lineNumbers"] as IdeSettingsForm["editor.lineNumbers"];
                if (typeof s["editor.fontLigatures"] === "boolean") next["editor.fontLigatures"] = s["editor.fontLigatures"] as boolean;
                if (typeof s["editor.tabSize"] === "number") next["editor.tabSize"] = s["editor.tabSize"] as IdeSettingsForm["editor.tabSize"];
                if (typeof s["files.insertFinalNewline"] === "boolean") next["files.insertFinalNewline"] = s["files.insertFinalNewline"] as boolean;
                if (typeof s["editor.renderWhitespace"] === "string") next["editor.renderWhitespace"] = s["editor.renderWhitespace"] as IdeSettingsForm["editor.renderWhitespace"];
                if (typeof s["terminal.integrated.fontSize"] === "number") next["terminal.integrated.fontSize"] = s["terminal.integrated.fontSize"] as number;
                if (typeof s["terminal.integrated.cursorStyle"] === "string") next["terminal.integrated.cursorStyle"] = s["terminal.integrated.cursorStyle"] as IdeSettingsForm["terminal.integrated.cursorStyle"];
                if (typeof s["telemetry.telemetryLevel"] === "string") next["telemetry.telemetryLevel"] = s["telemetry.telemetryLevel"] as IdeSettingsForm["telemetry.telemetryLevel"];
                if (typeof s["workbench.sideBar.location"] === "string") next["workbench.sideBar.location"] = s["workbench.sideBar.location"] as IdeSettingsForm["workbench.sideBar.location"];
                return next;
            });
        } catch { /* silent */ }
    }, []);

    // ── Push settings ───────────────────────────────────────────────────────────

    const pushAll = async (selectedTargets?: Set<IdeId>) => {
        const t = selectedTargets ?? targets;
        if (t.size === 0) return;
        setPushing(true);
        setPushResults(null);
        clearTimeout(dismissTimer.current);
        try {
            const payload = {
                sync_targets: [...t],
                settings: form,
            };
            const res = await fetch(`${API}/api/ide-settings/push`, {
                method: "POST",
                headers: { "Content-Type": "application/json" },
                body: JSON.stringify(payload),
            });
            const data = await res.json() as { results: PushResult[] };
            setPushResults(data.results);
            // Auto-dismiss success after 4 s
            if (data.results.every(r => r.ok)) {
                dismissTimer.current = setTimeout(() => setPushResults(null), 4000);
            }
        } catch (e) {
            setPushResults([{ ide: "network", ok: false, error: String(e) }]);
        } finally {
            setPushing(false);
        }
    };

    // ── Render ──────────────────────────────────────────────────────────────────

    return (
        <div className="flex-1 overflow-y-auto px-8 py-7 min-h-0 max-w-2xl mx-auto w-full">

            {/* Header */}
            <div className="mb-6">
                <h1 className="text-xl font-semibold text-zinc-100 tracking-tight">IDE Settings Sync</h1>
                <p className="mt-1 text-[13px] text-zinc-500">
                    Single source of truth — push 15 curated settings to all your IDEs at once.
                    Changes take effect instantly without restarting any IDE.
                </p>
            </div>

            {/* Push Result */}
            {pushResults && (
                <div className="mb-4">
                    <PushResultBar results={pushResults} onDismiss={() => setPushResults(null)} />
                </div>
            )}

            <div className="flex flex-col gap-4">

                {/* Target Picker */}
                <div className="rounded-xl bg-surface-2 border border-border px-5 py-4">
                    <div className="flex items-center justify-between gap-4 mb-4">
                        <div>
                            <h2 className="text-[13px] font-semibold uppercase tracking-widest text-zinc-400">
                                Sync Targets
                            </h2>
                            <p className="text-[11px] text-zinc-600 mt-0.5">
                                Select which IDEs will receive settings when you push.{" "}
                                <span className="text-zinc-500">Colored dot = settings.json found.</span>
                            </p>
                        </div>
                        <button id="ide-settings-refresh"
                            onClick={() => loadSettings()}
                            disabled={loading}
                            className="flex items-center gap-1.5 text-[11px] text-zinc-500 hover:text-zinc-300 transition-colors"
                        >
                            <IconRefresh spin={loading} />
                            Refresh
                        </button>
                    </div>
                    <IdeTargetSelector
                        targets={targets}
                        onChange={setTargets}
                        availability={availability}
                    />

                    {/* Hydrate from IDE */}
                    <div className="mt-4 pt-3 border-t border-border">
                        <HydratePicker availability={availability} onHydrate={hydrateFrom} />
                    </div>
                </div>

                {/* ── Section 1: AI & Automation ─────────────────────────────────── */}
                <Section icon={<IconSparkle />} title="AI & Automation">
                    <SettingRow
                        label="AI Inline Suggestions"
                        note="Show grayed-out code completions as you type (Copilot / Cursor)."
                    >
                        <Toggle
                            id="toggle-inline-suggest"
                            checked={form["editor.inlineSuggest.enabled"]}
                            onChange={v => set("editor.inlineSuggest.enabled", v)}
                        />
                    </SettingRow>

                    <SettingRow
                        label="Format on Save"
                        note="Disable when using Agent Mode — prevents formatter collisions mid-edit."
                    >
                        <Toggle
                            id="toggle-format-on-save"
                            checked={form["editor.formatOnSave"]}
                            onChange={v => set("editor.formatOnSave", v)}
                        />
                    </SettingRow>

                    <SettingRow
                        label="Auto Save"
                        note="When the editor automatically persists unsaved buffers."
                    >
                        <Select
                            id="select-auto-save"
                            value={form["files.autoSave"]}
                            options={[
                                { value: "off", label: "Off" },
                                { value: "afterDelay", label: "After Delay" },
                                { value: "onFocusChange", label: "On Focus Change" },
                                { value: "onWindowChange", label: "On Window Change" },
                            ]}
                            onChange={v => set("files.autoSave", v)}
                        />
                    </SettingRow>
                </Section>

                {/* ── Section 2: Appearance & Typography ────────────────────────── */}
                <Section icon={<IconEye />} title="Appearance & Typography">
                    <SettingRow label="Color Theme" note="Applied globally to every editor pane.">
                        <input
                            id="input-color-theme"
                            type="text"
                            value={form["workbench.colorTheme"]}
                            onChange={e => set("workbench.colorTheme", e.target.value)}
                            placeholder="Default Dark Modern"
                            className="h-8 px-3 w-52 rounded-md bg-surface-3 border border-border text-[12px] text-zinc-300
                placeholder-zinc-600 focus:outline-none focus:ring-1 focus:ring-accent/50"
                        />
                    </SettingRow>

                    <SettingRow label="Editor Font Size" note="Pixel size of code text in the editor.">
                        <NumberStepper
                            id="stepper-editor-font"
                            value={form["editor.fontSize"]}
                            min={8} max={32}
                            onChange={v => set("editor.fontSize", v)}
                        />
                    </SettingRow>

                    <SettingRow label="Minimap" note="Disable to reclaim screen real estate for large files.">
                        <Toggle
                            id="toggle-minimap"
                            checked={form["editor.minimap.enabled"]}
                            onChange={v => set("editor.minimap.enabled", v)}
                        />
                    </SettingRow>

                    <SettingRow label="Line Numbers">
                        <Select
                            id="select-line-numbers"
                            value={form["editor.lineNumbers"]}
                            options={[
                                { value: "on", label: "On" },
                                { value: "off", label: "Off" },
                                { value: "relative", label: "Relative" },
                            ]}
                            onChange={v => set("editor.lineNumbers", v)}
                        />
                    </SettingRow>

                    <SettingRow label="Font Ligatures" note="Enable ligature glyphs for operators like ≠, →, ===.">
                        <Toggle
                            id="toggle-ligatures"
                            checked={form["editor.fontLigatures"]}
                            onChange={v => set("editor.fontLigatures", v)}
                        />
                    </SettingRow>
                </Section>

                {/* ── Section 3: Coding Environment ─────────────────────────────── */}
                <Section icon={<IconCode />} title="Coding Environment">
                    <SettingRow label="Indent Size" note="Spaces per indent level for all languages.">
                        <Select
                            id="select-tab-size"
                            value={String(form["editor.tabSize"]) as "2" | "4" | "8"}
                            options={[
                                { value: "2", label: "2 spaces" },
                                { value: "4", label: "4 spaces" },
                                { value: "8", label: "8 spaces" },
                            ]}
                            onChange={v => set("editor.tabSize", Number(v) as 2 | 4 | 8)}
                        />
                    </SettingRow>

                    <SettingRow label="Insert Final Newline" note="POSIX compliance — ensures files end with \\n.">
                        <Toggle
                            id="toggle-final-newline"
                            checked={form["files.insertFinalNewline"]}
                            onChange={v => set("files.insertFinalNewline", v)}
                        />
                    </SettingRow>

                    <SettingRow label="Render Whitespace">
                        <Select
                            id="select-whitespace"
                            value={form["editor.renderWhitespace"]}
                            options={[
                                { value: "none", label: "None" },
                                { value: "boundary", label: "Boundary" },
                                { value: "all", label: "All" },
                            ]}
                            onChange={v => set("editor.renderWhitespace", v)}
                        />
                    </SettingRow>
                </Section>

                {/* ── Section 4: Terminal ────────────────────────────────────────── */}
                <Section icon={<IconTerminal />} title="Terminal">
                    <SettingRow label="Terminal Font Size" note="Larger text helps when tailing agent logs.">
                        <NumberStepper
                            id="stepper-terminal-font"
                            value={form["terminal.integrated.fontSize"]}
                            min={8} max={28}
                            onChange={v => set("terminal.integrated.fontSize", v)}
                        />
                    </SettingRow>

                    <SettingRow label="Cursor Style">
                        <Select
                            id="select-cursor-style"
                            value={form["terminal.integrated.cursorStyle"]}
                            options={[
                                { value: "block", label: "Block" },
                                { value: "line", label: "Line" },
                                { value: "underline", label: "Underline" },
                            ]}
                            onChange={v => set("terminal.integrated.cursorStyle", v)}
                        />
                    </SettingRow>
                </Section>

                {/* ── Section 5: System ─────────────────────────────────────────── */}
                <Section icon={<IconCog />} title="System">
                    <SettingRow
                        label="Telemetry Level"
                        note="Set to Off to disable all usage data sent to the IDE vendor."
                    >
                        <Select
                            id="select-telemetry"
                            value={form["telemetry.telemetryLevel"]}
                            options={[
                                { value: "off", label: "Off" },
                                { value: "error", label: "Error" },
                                { value: "all", label: "All" },
                            ]}
                            onChange={v => set("telemetry.telemetryLevel", v)}
                        />
                    </SettingRow>

                    <SettingRow label="Side Bar Location">
                        <Select
                            id="select-sidebar-location"
                            value={form["workbench.sideBar.location"]}
                            options={[
                                { value: "left", label: "Left" },
                                { value: "right", label: "Right" },
                            ]}
                            onChange={v => set("workbench.sideBar.location", v)}
                        />
                    </SettingRow>
                </Section>

                {/* ── Action Footer ──────────────────────────────────────────────── */}
                <div className="rounded-xl bg-surface-2 border border-border px-5 py-4">
                    <div className="flex flex-col gap-3">

                        {/* Push to selected */}
                        <div className="flex items-center justify-between gap-4">
                            <div>
                                <p className="text-[13px] font-medium text-zinc-200">Push to Selected IDEs</p>
                                <p className="text-[11px] text-zinc-600 mt-0.5">
                                    Merges only the 15 managed keys — all other settings are untouched.
                                    A <code className="text-zinc-500 bg-surface-3 px-1 rounded">settings.json.backup</code> is created automatically.
                                </p>
                            </div>
                            <button
                                id="btn-push-selected"
                                onClick={() => pushAll()}
                                disabled={pushing || targets.size === 0}
                                className={[
                                    "flex items-center gap-2 px-4 py-2 rounded-lg text-[13px] font-semibold transition-all duration-150 shrink-0",
                                    pushing || targets.size === 0
                                        ? "bg-surface-3 text-zinc-600 cursor-not-allowed"
                                        : "bg-accent hover:brightness-110 text-white shadow-sm hover:shadow-accent/30",
                                ].join(" ")}
                            >
                                {pushing ? <IconRefresh spin /> : <IconPush />}
                                {pushing ? "Pushing…" : `Push to ${targets.size} IDE${targets.size !== 1 ? "s" : ""}`}
                            </button>
                        </div>

                        {/* Push to all */}
                        <div className="pt-3 border-t border-border flex items-center justify-between gap-4">
                            <p className="text-[12px] text-zinc-500">
                                Or push to every installed IDE simultaneously.
                            </p>
                            <button
                                id="btn-push-all"
                                onClick={() => pushAll(new Set(ALL_IDES))}
                                disabled={pushing}
                                className="flex items-center gap-2 px-3 py-1.5 rounded-md text-[12px] font-medium transition-colors
                  bg-surface-3 border border-border text-zinc-400 hover:text-zinc-200 hover:border-zinc-500
                  disabled:opacity-50 disabled:cursor-not-allowed"
                            >
                                <IconCheck />
                                Push to All
                            </button>
                        </div>
                    </div>
                </div>

            </div>
        </div>
    );
}
