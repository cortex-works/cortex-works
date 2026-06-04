import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useRulesStore } from "./useRulesStore";

// ── Icons ─────────────────────────────────────────────────────────────────
const IconCheckCircle = () => <svg className="w-4 h-4 text-emerald-400" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2}><path strokeLinecap="round" strokeLinejoin="round" d="M9 12l2 2 4-4m6 2a9 9 0 11-18 0 9 9 0 0118 0z" /></svg>;
const IconWarn = () => <svg className="w-4 h-4 text-amber-400" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2}><path strokeLinecap="round" strokeLinejoin="round" d="M12 9v2m0 4h.01m-6.938 4h13.856c1.54 0 2.502-1.667 1.732-3L13.732 4c-.77-1.333-2.694-1.333-3.464 0L3.34 16c-.77 1.333.192 3 1.732 3z" /></svg>;
const IconXCircle = () => <svg className="w-4 h-4 text-red-400" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2}><path strokeLinecap="round" strokeLinejoin="round" d="M10 14l2-2m0 0l2-2m-2 2l-2-2m2 2l2 2m7-2a9 9 0 11-18 0 9 9 0 0118 0z" /></svg>;
const IconPush = () => <svg className="w-4 h-4" flex-shrink-0="true" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2}><path strokeLinecap="round" strokeLinejoin="round" d="M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-8l-4-4m0 0L8 8m4-4v12" /></svg>;
const IconEye = () => <svg className="w-4 h-4" flex-shrink-0="true" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2}><path strokeLinecap="round" strokeLinejoin="round" d="M15 12a3 3 0 11-6 0 3 3 0 016 0z" /><path strokeLinecap="round" strokeLinejoin="round" d="M2.458 12C3.732 7.943 7.523 5 12 5c4.478 0 8.268 2.943 9.542 7-1.274 4.057-5.064 7-9.542 7-4.477 0-8.268-2.943-9.542-7z" /></svg>;
const IconPlus = () => <svg className="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2}><path strokeLinecap="round" strokeLinejoin="round" d="M12 4v16m8-8H4" /></svg>;
const IconSparkles = () => <svg className="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2}><path strokeLinecap="round" strokeLinejoin="round" d="M5 3v4M3 5h4M6 17v4m-2-2h4m5-16l2.286 6.857L21 12l-5.714 2.143L13 21l-2.286-6.857L5 12l5.714-2.143L13 3z" /></svg>;

type RuleBlock = { id: string; category: string; content: string; contentJson?: string; isDualView?: boolean };
type Codebase = { id: string; name: string; path: string; status: string; template: string; ruleBlocks: RuleBlock[] };
type SnapshotCodebase = { project_path: string; name: string; status: string };
type RulesBootstrapSettings = { enabled: boolean; disabled_ides: string[]; disabled_codebases: string[] };
type RulesEngineState = {
    rules_engine_enabled: boolean;
    super_global_enabled: boolean;
    super_global_content: string;
    super_global_json: string;
    super_global_dual: boolean;
    ide_data: Record<string, { content: string; content_json: string; is_dual_view: boolean }>;
    codebases: Array<{
        id: string;
        name: string;
        path: string;
        status: string;
        template: string;
        rule_blocks: Array<{ id: string; category: string; content: string; content_json: string; is_dual_view: boolean }>;
    }>;
};

const DualEditor = ({
    content,
    contentJson,
    isDualView,
    onChangeContent,
    onChangeJson,
    onOptimize,
    placeholder,
    className = "h-64"
}: {
    content: string;
    contentJson?: string;
    isDualView?: boolean;
    onChangeContent: (val: string) => void;
    onChangeJson: (val: string) => void;
    onOptimize: () => void;
    placeholder?: string;
    className?: string;
}) => (
    <div className={`flex w-full ${isDualView ? "divide-x divide-border" : ""} ${className}`}>
        <textarea
            className={`w-full h-full bg-surface-1 p-4 text-[13px] text-zinc-300 font-mono resize-none focus:outline-none focus:bg-surface-1/50 transition-colors ${isDualView ? "w-1/2" : ""}`}
            value={content}
            onChange={e => onChangeContent(e.target.value)}
            placeholder={placeholder}
        />
        {isDualView && (
            <div className="w-1/2 flex flex-col relative h-full">
                <textarea
                    className="w-full h-full bg-surface-2/30 px-4 py-4 text-[13px] text-emerald-400 font-mono resize-none focus:outline-none focus:bg-surface-1/50 transition-colors"
                    value={contentJson || ""}
                    onChange={e => onChangeJson(e.target.value)}
                    placeholder={`{"sys":"...", "banned":[]}`}
                />
                <button
                    className="absolute bottom-3 right-3 flex items-center gap-1.5 px-3 py-1.5 bg-accent/10 hover:bg-accent/20 border border-accent/20 text-accent-light rounded text-[11px] font-medium transition-colors backdrop-blur-sm shadow-sm"
                    onClick={onOptimize}
                >
                    <IconSparkles /> AI Optimize
                </button>
            </div>
        )}
    </div>
);

const TEMPLATES = ["None", "Rust + Tauri", "Next.js + TS", "Flutter", "Python Data Science"];
const IDE_PROFILES = ["Antigravity", "Claude Code", "Codex", "Cursor", "Droid", "Gemini", "VS Code Copilot", "Windsurf"];
const GLOBAL_RULE_SNIPPETS = [
    "Always write tests for new behavior.",
    "Never use Python when a shell command or built-in tool is sufficient.",
    "Prefer focused edits over broad rewrites.",
];
const RULES_ENGINE_STORAGE_KEY = "cortex_studio_rules_engine_state_v1";

function loadRulesEngineCacheState(): Partial<{
    rulesEngineEnabled: boolean;
    superGlobalEnabled: boolean;
    superGlobalContent: string;
    superGlobalDual: boolean;
    ideData: Record<string, { content: string; contentJson: string; isDualView: boolean }>;
    codebases: Codebase[];
}> {
    try {
        const raw = localStorage.getItem(RULES_ENGINE_STORAGE_KEY);
        if (!raw) return {};
        return JSON.parse(raw);
    } catch {
        return {};
    }
}

export default function RulesEnginePage() {
    const persisted = loadRulesEngineCacheState();
    const [rulesEngineEnabled, setRulesEngineEnabled] = useState(persisted.rulesEngineEnabled ?? true);
    const [activeTab, setActiveTab] = useState<"super" | "ide" | "codebase" | "sync-default">("super");
    const [superGlobalEnabled, setSuperGlobalEnabled] = useState(persisted.superGlobalEnabled ?? true);
    const [superGlobalContent, setSuperGlobalContent] = useState(persisted.superGlobalContent ?? "# SUPER GLOBAL RULES\n[FORMAT]: Robot-only.\n[FIRST]: memory_retriever -> cortex_get_rules -> code_explorer(map_overview).\n[ROUTE]: symbol=>act_edit_ast ; data=>act_edit_data_graph ; markup=>act_edit_markup ; env/docs=>patch_file.\n[SAFE]: blast_radius+chronos before destructive refactor.\n[VERIFY]: run_diagnostics after edits.\n[END]: summarize outcomes in final response.");
    const [superGlobalJson, setSuperGlobalJson] = useState("");
    const [superGlobalDual, setSuperGlobalDual] = useState(persisted.superGlobalDual ?? false);

    const [activeIde, setActiveIde] = useState(IDE_PROFILES[0]);
    const [ideData, setIdeData] = useState<Record<string, { content: string, contentJson: string, isDualView: boolean }>>(persisted.ideData ?? {});
    const [defaultSyncRules, setDefaultSyncRules] = useState("# 🚨 CORTEX SYSTEM BOOTSTRAP\n[FORMAT]: Robot-only.\n[SYNC-RULES]: technical rules source = cortex_get_rules ONLY.\n[SYNC-RULES]: re-fetch when file_path/scope changes; no stale cache.\n");
    const [syncRulesSaving, setSyncRulesSaving] = useState(false);
    const [syncRulesNotice, setSyncRulesNotice] = useState<string>("");
    const [superSaveNotice, setSuperSaveNotice] = useState<string>("");
    const [ideSaveNotice, setIdeSaveNotice] = useState<string>("");
    const [codebaseSaveNotice, setCodebaseSaveNotice] = useState<string>("");
    const [bootstrapSettings, setBootstrapSettings] = useState<RulesBootstrapSettings>({
        enabled: true,
        disabled_ides: [],
        disabled_codebases: [],
    });
    const {
        globalInstructions,
        globalInstructionsJson,
        globalInstructionsDual,
        globalInstructionsEnabled,
        isLoading: globalInstructionsLoading,
        isSaving: globalInstructionsSaving,
        saveMessage: globalInstructionsNotice,
        lastSavedAt: globalInstructionsSavedAt,
        hasUnsavedChanges: globalInstructionsDirty,
        loadRules,
        setGlobalInstructions,
        setGlobalInstructionsJson,
        setGlobalInstructionsDual,
        setGlobalInstructionsEnabled,
        appendSnippet,
        saveRules,
        resetRules,
    } = useRulesStore();

    useEffect(() => {
        void loadRules();

        invoke<RulesEngineState>("get_rules_engine_state")
            .then((state) => {
                setRulesEngineEnabled(state.rules_engine_enabled);
                setSuperGlobalEnabled(state.super_global_enabled);
                setSuperGlobalContent(state.super_global_content);
                setSuperGlobalJson(state.super_global_json);
                setSuperGlobalDual(state.super_global_dual);
                const normalizedIdeData = Object.fromEntries(
                    Object.entries(state.ide_data || {}).map(([key, value]) => [key, {
                        content: value.content,
                        contentJson: value.content_json,
                        isDualView: value.is_dual_view,
                    }])
                );
                setIdeData(normalizedIdeData);
                if ((state.codebases || []).length > 0) {
                    const mappedCodebases = state.codebases.map((codebase) => ({
                        id: codebase.id,
                        name: codebase.name,
                        path: codebase.path,
                        status: codebase.status,
                        template: codebase.template,
                        ruleBlocks: (codebase.rule_blocks || []).map((block) => ({
                            id: block.id,
                            category: block.category,
                            content: block.content,
                            contentJson: block.content_json,
                            isDualView: block.is_dual_view,
                        })),
                    }));
                    setCodebases(mappedCodebases);
                    setSelectedCodebaseId(mappedCodebases[0]?.id ?? "");
                }
            })
            .catch(() => {
                // keep local fallback
            });

        invoke<string>("get_default_sync_rules")
            .then((rules) => {
                if (rules && rules.trim().length > 0) {
                    setDefaultSyncRules(rules);
                }
            })
            .catch(() => {
                // keep local fallback
            });

        invoke<RulesBootstrapSettings>("get_rules_bootstrap_settings")
            .then((settings) => setBootstrapSettings(settings))
            .catch(() => {
                // keep fallback
            });

        invoke<SnapshotCodebase[]>("get_codebase_sync_snapshot")
            .then((rows) => {
                if (!rows || rows.length === 0) return;
                const mapped: Codebase[] = rows.map((row, index) => ({
                    id: `${index + 1}`,
                    name: row.name,
                    path: row.project_path,
                    status: row.status === "Synced" ? "active" : row.status === "Stale" ? "needs_sync" : "no_rules",
                    template: "None",
                    ruleBlocks: [],
                }));
                setCodebases(prev => {
                    const prevByPath = new Map(prev.map(p => [p.path, p]));
                    const merged = mapped.map(next => {
                        const old = prevByPath.get(next.path);
                        if (!old) return next;
                        return {
                            ...next,
                            template: old.template,
                            ruleBlocks: old.ruleBlocks,
                        };
                    });
                    if (merged.length > 0) {
                        setSelectedCodebaseId(merged[0].id);
                    }
                    return merged;
                });
            })
            .catch(() => {
                // keep fallback
            });
    }, [loadRules]);

    useEffect(() => {
        if (superGlobalContent !== globalInstructions) {
            setSuperGlobalContent(globalInstructions);
        }
        if (superGlobalJson !== globalInstructionsJson) {
            setSuperGlobalJson(globalInstructionsJson);
        }
        if (superGlobalDual !== globalInstructionsDual) {
            setSuperGlobalDual(globalInstructionsDual);
        }
        if (superGlobalEnabled !== globalInstructionsEnabled) {
            setSuperGlobalEnabled(globalInstructionsEnabled);
        }
    }, [
        globalInstructions,
        globalInstructionsEnabled,
        globalInstructionsDual,
        globalInstructionsJson,
        superGlobalContent,
        superGlobalDual,
        superGlobalEnabled,
        superGlobalJson,
    ]);

    const persistBootstrapSettings = async (next: RulesBootstrapSettings) => {
        setBootstrapSettings(next);
        try {
            await invoke("set_rules_bootstrap_settings", { payload: next });
        } catch {
            // optimistic UI
        }
    };

    const ideKey = (ide: string) => ide.toLowerCase().replace(/ /g, "");
    const isIdeDisabled = (ide: string) => bootstrapSettings.disabled_ides.includes(ideKey(ide));
    const toggleIdeDisabled = (ide: string) => {
        const key = ideKey(ide);
        const next = new Set(bootstrapSettings.disabled_ides);
        if (next.has(key)) next.delete(key);
        else next.add(key);
        void persistBootstrapSettings({
            ...bootstrapSettings,
            disabled_ides: Array.from(next),
        });
    };

    const disabledCodebaseSet = useMemo(
        () => new Set(bootstrapSettings.disabled_codebases),
        [bootstrapSettings.disabled_codebases]
    );

    const toggleCodebaseDisabled = (path: string) => {
        const next = new Set(bootstrapSettings.disabled_codebases);
        if (next.has(path)) next.delete(path);
        else next.add(path);
        void persistBootstrapSettings({
            ...bootstrapSettings,
            disabled_codebases: Array.from(next),
        });
    };

    const currentIde = ideData[activeIde] || {
        content: defaultSyncRules,
        contentJson: "",
        isDualView: false,
    };

    const updateIde = (field: "content" | "contentJson" | "isDualView", value: any) => {
        setIdeData(prev => ({
            ...prev,
            [activeIde]: { ...currentIde, [field]: value }
        }));
    };

    // Manage dynamic codebase state
    const [codebases, setCodebases] = useState<Codebase[]>(persisted.codebases?.length ? persisted.codebases : []);
    const [selectedCodebaseId, setSelectedCodebaseId] = useState((persisted.codebases?.[0]?.id) ?? "");
    const selectedCodebase = codebases.find(c => c.id === selectedCodebaseId);

    const persistRulesEngineState = async () => {
        const payload = {
            rules_engine_enabled: rulesEngineEnabled,
            super_global_enabled: superGlobalEnabled,
            super_global_content: superGlobalContent,
            super_global_json: superGlobalJson,
            super_global_dual: superGlobalDual,
            ide_data: Object.fromEntries(
                Object.entries(ideData).map(([key, value]) => [key, {
                    content: value.content,
                    content_json: value.contentJson,
                    is_dual_view: value.isDualView,
                }])
            ),
            codebases: codebases.map((codebase) => ({
                id: codebase.id,
                name: codebase.name,
                path: codebase.path,
                status: codebase.status,
                template: codebase.template,
                rule_blocks: codebase.ruleBlocks.map((block) => ({
                    id: block.id,
                    category: block.category,
                    content: block.content,
                    content_json: block.contentJson || "",
                    is_dual_view: Boolean(block.isDualView),
                })),
            })),
        };
        try {
            localStorage.setItem(
                RULES_ENGINE_STORAGE_KEY,
                JSON.stringify({
                    rulesEngineEnabled,
                    superGlobalEnabled,
                    superGlobalContent,
                    superGlobalJson,
                    superGlobalDual,
                    ideData,
                    codebases,
                })
            );
            await invoke("set_rules_engine_state", { payload });
            return true;
        } catch {
            return false;
        }
    };

    // Preview Modal State
    const [showPreview, setShowPreview] = useState(false);

    const updateRuleBlock = (blockId: string, field: keyof RuleBlock, value: any) => {
        setCodebases(prev => prev.map(cb => {
            if (cb.id !== selectedCodebaseId) return cb;
            return {
                ...cb,
                ruleBlocks: cb.ruleBlocks.map(b => b.id === blockId ? { ...b, [field]: value } : b)
            };
        }));
    };

    const addRuleBlock = () => {
        setCodebases(prev => prev.map(cb => {
            if (cb.id !== selectedCodebaseId) return cb;
            return {
                ...cb,
                ruleBlocks: [...cb.ruleBlocks, { id: `new-${Date.now()}`, category: "New Category", content: "" }]
            };
        }));
    };

    const removeRuleBlock = (blockId: string) => {
        setCodebases(prev => prev.map(cb => {
            if (cb.id !== selectedCodebaseId) return cb;
            return {
                ...cb,
                ruleBlocks: cb.ruleBlocks.filter(b => b.id !== blockId)
            };
        }));
    };

    const handleCompile = async () => {
        if (!selectedCodebase || !rulesEngineEnabled) return;
        try {
            const ideKey = activeIde.toLowerCase().replace(/ /g, "");
            const res = await invoke("compile_rules", {
                projectPath: selectedCodebase.path,
                ide: ideKey,
                mode: "auto",
                superGlobalRules: superGlobalEnabled ? superGlobalContent : "",
                ideSpecificRules: currentIde.content,
                codebaseTechRules: selectedCodebase.ruleBlocks.map(b => `# ${b.category}\n${b.content}`).join("\n\n"),
                engineEnabled: rulesEngineEnabled
            });
            alert(res);
        } catch (e) {
            alert(`Error: ${e}`);
        }
    };

    const handleGlobalInstructionsChange = (value: string) => {
        setGlobalInstructions(value);
        setSuperGlobalContent(value);
    };

    return (
        <div className="flex-1 overflow-y-auto px-8 py-7 min-h-0 text-zinc-300 flex flex-col h-full relative">
            {/* Header */}
            <div className="mb-6 flex items-start justify-between">
                <div>
                    <h1 className="text-xl font-semibold text-zinc-100 tracking-tight flex items-center gap-4">
                        Rules Engine
                        <label className="flex items-center cursor-pointer select-none">
                            <div className="relative">
                                <input type="checkbox" className="sr-only" checked={rulesEngineEnabled} onChange={() => setRulesEngineEnabled(!rulesEngineEnabled)} />
                                <div className={`block w-10 h-6 rounded-full transition-colors ${rulesEngineEnabled ? 'bg-accent' : 'bg-surface-3 border border-border'}`}></div>
                                <div className={`dot absolute left-1 top-1 bg-white w-4 h-4 rounded-full transition-transform duration-200 ${rulesEngineEnabled ? 'transform translate-x-4' : ''}`}></div>
                            </div>
                            <span className="ml-3 text-[13px] text-zinc-400 font-medium">Master Toggle</span>
                        </label>
                    </h1>
                    <p className="mt-1 text-[13px] text-zinc-500">
                        Centralized hierarchy for all AI assistant rules. Compile to `.cursorrules` or other local configurations automatically.
                    </p>
                </div>
                <button
                    onClick={handleCompile}
                    disabled={!rulesEngineEnabled}
                    className={`shrink-0 flex items-center gap-2 px-5 py-2.5 rounded-lg text-[13px] font-medium transition-all ${rulesEngineEnabled ? "bg-accent hover:bg-accent-light text-white shadow-glow hover:shadow-glow-large" : "bg-surface-3 text-zinc-500 cursor-not-allowed border border-border"}`}
                >
                    <IconPush /> Compile & Push rules
                </button>
            </div>

            <div className="mb-6 rounded-xl border border-border bg-surface-2 shadow-card-hover overflow-hidden">
                <div className="flex flex-col gap-4 border-b border-border px-5 py-4 lg:flex-row lg:items-start lg:justify-between">
                    <div className="max-w-2xl">
                        <p className="text-[10px] font-semibold uppercase tracking-[0.24em] text-zinc-500">Global Custom Instructions</p>
                        <h2 className="mt-1 text-[15px] font-semibold text-zinc-100">Studio-wide agent guidance</h2>
                        <p className="mt-1 text-[12px] leading-relaxed text-zinc-500">
                            Define the global instructions every workflow should inherit. This panel now persists through the local cortex-sync API into the shared rules state file.
                        </p>
                        <p className="mt-2 text-[11px] text-zinc-600">
                            {globalInstructionsLoading
                                ? "Loading global instructions from backend..."
                                : globalInstructionsNotice ?? (globalInstructionsSavedAt ? `Last saved ${new Date(globalInstructionsSavedAt).toLocaleTimeString()}` : "No saved global instructions yet.")}
                        </p>
                    </div>
                    <div className="flex flex-wrap items-center gap-2">
                        <button
                            onClick={resetRules}
                            disabled={globalInstructionsSaving || globalInstructionsLoading}
                            className="px-3 py-1.5 rounded border border-border bg-surface-3 text-[11px] text-zinc-300 hover:bg-surface-4 disabled:opacity-50"
                        >
                            Reset
                        </button>
                        <button
                            onClick={() => void saveRules()}
                            disabled={globalInstructionsSaving || globalInstructionsLoading || !globalInstructionsDirty}
                            className="px-3 py-1.5 rounded border border-accent/40 bg-accent/10 text-[11px] text-accent hover:bg-accent/20 disabled:opacity-50"
                        >
                            {globalInstructionsSaving ? "Saving..." : globalInstructionsDirty ? "Save Rules" : "Saved"}
                        </button>
                    </div>
                </div>

                <div className="px-5 py-4">
                    <textarea
                        value={globalInstructions}
                        onChange={(e) => handleGlobalInstructionsChange(e.target.value)}
                        disabled={globalInstructionsLoading}
                        spellCheck={false}
                        placeholder="Always write tests. Never use Python. Prefer surgical patches."
                        className="h-64 w-full resize-y rounded-xl border border-border bg-surface-1 px-4 py-3 text-[13px] font-mono text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/30"
                    />

                    <div className="mt-3 flex flex-wrap items-center gap-2">
                        {GLOBAL_RULE_SNIPPETS.map((snippet) => (
                            <button
                                key={snippet}
                                onClick={() => appendSnippet(snippet)}
                                className="rounded-full border border-border bg-surface-3 px-3 py-1 text-[11px] text-zinc-300 transition-colors hover:bg-surface-4"
                            >
                                {snippet}
                            </button>
                        ))}
                    </div>
                </div>
            </div>

            {/* Tabs */}
            <div className="flex gap-1 mb-6 border-b border-border/50 pb-px shrink-0">
                {[
                    { id: "super", label: "Super Global Rules" },
                    { id: "ide", label: "IDE Profiles" },
                    { id: "codebase", label: "Codebase Rules" },
                    { id: "sync-default", label: "Default Rules Sync" }
                ].map((tab) => (
                    <button
                        key={tab.id}
                        onClick={() => setActiveTab(tab.id as any)}
                        className={`px-4 py-2 text-[13px] font-medium border-b-2 transition-colors ${activeTab === tab.id
                            ? "border-accent text-accent"
                            : "border-transparent text-zinc-500 hover:text-zinc-300 hover:border-zinc-700"
                            }`}
                    >
                        {tab.label}
                    </button>
                ))}
            </div>

            {/* Content */}
            <div className={`flex-1 flex flex-col min-h-0 transition-opacity duration-300 ${!rulesEngineEnabled ? 'opacity-50 pointer-events-none' : ''}`}>
                {/* SUPER GLOBAL */}
                {activeTab === "super" && (
                    <div className="flex flex-col h-full bg-surface-2 border border-border rounded-xl p-0 shadow-sm overflow-hidden">
                        <div className="flex items-start justify-between p-5 border-b border-border bg-surface-2">
                            <div>
                                <h2 className="text-[14px] font-semibold text-zinc-100">Super Global Override</h2>
                                <p className="text-[12px] text-zinc-500 mt-0.5 mb-3">Applies unconditionally to all AI requests across every IDE and project.</p>
                                <p className="text-[11px] text-zinc-500 mb-3">{superSaveNotice || ""}</p>
                                <button onClick={() => {
                                    const next = !superGlobalDual;
                                    setSuperGlobalDual(next);
                                    setGlobalInstructionsDual(next);
                                }} className={`text-[11px] px-2.5 py-1.5 rounded transition-colors border ${superGlobalDual ? "bg-accent/20 border-accent/30 text-accent-light" : "bg-surface-3 border-transparent text-zinc-400 hover:text-zinc-200"}`}>Dual View: {superGlobalDual ? "ON" : "OFF"}</button>
                            </div>
                            <div className="flex items-center gap-4">
                                <button
                                    onClick={() => {
                                        setGlobalInstructionsEnabled(superGlobalEnabled);
                                        setGlobalInstructionsJson(superGlobalJson);
                                        setGlobalInstructionsDual(superGlobalDual);
                                        void persistRulesEngineState().then(async (ok) => {
                                            if (ok) {
                                                await saveRules();
                                            }
                                            setSuperSaveNotice(ok ? "Saved Super Global rules." : "Save failed.");
                                        });
                                    }}
                                    className="px-3 py-1.5 rounded-md text-[12px] font-medium bg-accent hover:bg-accent-light text-white"
                                >
                                    Save Rules
                                </button>
                                <label className="flex items-center cursor-pointer select-none">
                                    <div className="relative">
                                        <input type="checkbox" className="sr-only" checked={superGlobalEnabled} onChange={() => {
                                            const next = !superGlobalEnabled;
                                            setSuperGlobalEnabled(next);
                                            setGlobalInstructionsEnabled(next);
                                        }} />
                                        <div className={`block w-10 h-6 rounded-full transition-colors ${superGlobalEnabled ? 'bg-accent' : 'bg-surface-3 border border-border'}`}></div>
                                        <div className={`dot absolute left-1 top-1 bg-white w-4 h-4 rounded-full transition-transform duration-200 ${superGlobalEnabled ? 'transform translate-x-4' : ''}`}></div>
                                    </div>
                                    <span className="ml-3 text-[13px] text-zinc-200 font-medium">Enable</span>
                                </label>
                            </div>
                        </div>
                        <DualEditor
                            content={superGlobalContent}
                            contentJson={superGlobalJson}
                            isDualView={superGlobalDual}
                            onChangeContent={handleGlobalInstructionsChange}
                            onChangeJson={(value) => {
                                setSuperGlobalJson(value);
                                setGlobalInstructionsJson(value);
                            }}
                            onOptimize={async () => {
                                try {
                                    const res = await invoke<string>("optimize_rule_to_json", { text: superGlobalContent });
                                    setSuperGlobalJson(res);
                                    setGlobalInstructionsJson(res);
                                } catch (e) {
                                    const fallback = JSON.stringify({ "sys": "auto-optimized rule via cortex-studio AI adapter", "banned": ["rm"] });
                                    setSuperGlobalJson(fallback);
                                    setGlobalInstructionsJson(fallback);
                                }
                            }}
                            className="flex-1"
                        />
                    </div>
                )}

                {/* IDE PROFILES */}
                {activeTab === "ide" && (
                    <div className="flex h-full gap-6">
                        <div className="w-56 shrink-0 flex flex-col gap-2">
                            <h3 className="text-[11px] font-semibold uppercase tracking-widest text-zinc-500 mb-2 pl-1">Select Profile</h3>
                            {IDE_PROFILES.map(ide => (
                                <button
                                    key={ide}
                                    onClick={() => setActiveIde(ide)}
                                    className={`px-3 py-2.5 text-left text-[13px] rounded-lg transition-colors border ${activeIde === ide
                                        ? "bg-accent-muted border-accent/20 text-accent font-medium shadow-inner"
                                        : "bg-surface-2 border-border text-zinc-400 hover:bg-surface-3"
                                        }`}
                                >
                                    <div className="flex items-center justify-between gap-2">
                                        <span>{ide}</span>
                                        <button
                                            onClick={(e) => {
                                                e.stopPropagation();
                                                toggleIdeDisabled(ide);
                                            }}
                                            className={`text-[10px] px-2 py-0.5 rounded border ${isIdeDisabled(ide)
                                                ? "bg-red-500/15 text-red-400 border-red-500/25"
                                                : "bg-emerald-500/10 text-emerald-400 border-emerald-500/25"
                                            }`}
                                        >
                                            {isIdeDisabled(ide) ? "Sync OFF" : "Sync ON"}
                                        </button>
                                    </div>
                                </button>
                            ))}
                        </div>
                        <div className="flex-1 flex flex-col bg-surface-2 border border-border rounded-xl p-0 shadow-sm overflow-hidden">
                            <div className="flex items-start justify-between p-5 border-b border-border bg-surface-2">
                                <div>
                                    <h2 className="text-[14px] font-semibold text-zinc-100">{activeIde} Behavior Rules</h2>
                                    <p className="text-[12px] text-zinc-500 mt-0.5 mb-3">Rules specific to how {activeIde} operates and interacts with your environment.</p>
                                    <p className="text-[11px] text-zinc-500 mb-3">{ideSaveNotice || ""}</p>
                                    <button onClick={() => updateIde("isDualView", !currentIde.isDualView)} className={`text-[11px] px-2.5 py-1.5 rounded transition-colors border ${currentIde.isDualView ? "bg-accent/20 border-accent/30 text-accent-light" : "bg-surface-3 border-transparent text-zinc-400 hover:text-zinc-200"}`}>Dual View: {currentIde.isDualView ? "ON" : "OFF"}</button>
                                </div>
                                <button
                                    onClick={() => {
                                        void persistRulesEngineState().then((ok) => {
                                            setIdeSaveNotice(ok ? `Saved ${activeIde} rules.` : "Save failed.");
                                        });
                                    }}
                                    className="px-3 py-1.5 rounded-md text-[12px] font-medium bg-accent hover:bg-accent-light text-white"
                                >
                                    Save Rules
                                </button>
                            </div>
                            <DualEditor
                                content={currentIde.content}
                                contentJson={currentIde.contentJson}
                                isDualView={currentIde.isDualView}
                                onChangeContent={v => updateIde("content", v)}
                                onChangeJson={v => updateIde("contentJson", v)}
                                onOptimize={async () => {
                                    try {
                                        const res = await invoke<string>("optimize_rule_to_json", { text: currentIde.content });
                                        updateIde("contentJson", res);
                                    } catch (e) {
                                        updateIde("contentJson", JSON.stringify({ "sys": "auto-optimized rule via cortex-studio AI adapter", "banned": ["rm"] }));
                                    }
                                }}
                                className="flex-1"
                            />
                        </div>
                    </div>
                )}

                {/* DEFAULT RULES SYNC */}
                {activeTab === "sync-default" && (
                    <div className="flex flex-col h-full bg-surface-2 border border-border rounded-xl p-0 shadow-sm overflow-hidden">
                        <div className="flex items-start justify-between p-5 border-b border-border bg-surface-2">
                            <div>
                                <h2 className="text-[14px] font-semibold text-zinc-100">Default Rules Sync</h2>
                                <p className="text-[12px] text-zinc-500 mt-0.5">
                                    This template replaces default IDE sync rules and is used by bootstrap sync.
                                </p>
                            </div>
                            <div className="flex items-center gap-2">
                                <button
                                    onClick={async () => {
                                        setSyncRulesSaving(true);
                                        setSyncRulesNotice("");
                                        try {
                                            await invoke("set_default_sync_rules", { content: defaultSyncRules });
                                            setSyncRulesNotice("Saved");
                                        } catch (e) {
                                            setSyncRulesNotice(`Save failed: ${e}`);
                                        } finally {
                                            setSyncRulesSaving(false);
                                        }
                                    }}
                                    disabled={syncRulesSaving}
                                    className={`px-4 py-2 rounded-md text-[12px] font-medium transition-colors ${syncRulesSaving ? "bg-surface-3 text-zinc-500" : "bg-accent hover:bg-accent-light text-white"}`}
                                >
                                    {syncRulesSaving ? "Saving..." : "Save Rules"}
                                </button>
                            </div>
                        </div>

                        <textarea
                            className="flex-1 w-full bg-surface-1 p-4 text-[13px] text-zinc-300 font-mono resize-none focus:outline-none focus:bg-surface-1/50 transition-colors"
                            value={defaultSyncRules}
                            onChange={(e) => setDefaultSyncRules(e.target.value)}
                        />

                        <div className="px-5 py-3 border-t border-border text-[11px] text-zinc-500">
                            {syncRulesNotice || "MANDATORY: keep instructions concise and strict for cortex_get_rules workflow."}
                        </div>
                    </div>
                )}

                {/* CODEBASE RULES */}
                {activeTab === "codebase" && (
                    <div className="flex h-full gap-6">
                        {/* List */}
                        <div className="w-[300px] shrink-0 flex flex-col bg-surface-2 border border-border rounded-xl overflow-hidden shadow-sm">
                            <div className="p-4 border-b border-border/50 bg-surface-2/50 shrink-0">
                                <h3 className="text-[12px] font-semibold text-zinc-300">Tracked Codebases</h3>
                            </div>
                            <div className="flex-1 overflow-y-auto">
                                {codebases.map(cb => (
                                    <button
                                        key={cb.id}
                                        onClick={() => setSelectedCodebaseId(cb.id)}
                                        className={`w-full flex items-center justify-between px-4 py-3.5 text-left border-b border-border/50 last:border-0 transition-colors ${selectedCodebase?.id === cb.id ? "bg-accent-muted" : "hover:bg-surface-3"
                                            }`}
                                    >
                                        <div className="min-w-0 pr-3">
                                            <div className="text-[13px] font-medium text-zinc-100 truncate">{cb.name}</div>
                                            <div className="text-[10px] text-zinc-500 truncate mt-1" title={cb.path}>{cb.path}</div>
                                        </div>
                                        <div className="shrink-0 flex items-center gap-2 justify-center">
                                            {cb.status === "active" && <IconCheckCircle />}
                                            {cb.status === "needs_sync" && <IconWarn />}
                                            {cb.status === "no_rules" && <IconXCircle />}
                                            <button
                                                onClick={(e) => {
                                                    e.stopPropagation();
                                                    toggleCodebaseDisabled(cb.path);
                                                }}
                                                className={`text-[10px] px-2 py-0.5 rounded border ${disabledCodebaseSet.has(cb.path)
                                                    ? "bg-red-500/15 text-red-400 border-red-500/25"
                                                    : "bg-emerald-500/10 text-emerald-400 border-emerald-500/25"
                                                }`}
                                            >
                                                {disabledCodebaseSet.has(cb.path) ? "OFF" : "ON"}
                                            </button>
                                        </div>
                                    </button>
                                ))}
                            </div>
                        </div>

                        {/* Editor */}
                        {selectedCodebase ? (
                            <div className="flex-1 flex flex-col bg-surface-2 border border-border rounded-xl p-5 shadow-sm min-w-0">
                                <div className="flex items-start justify-between mb-5">
                                    <div className="min-w-0 pr-4">
                                        <h2 className="text-[15px] font-semibold text-zinc-100 truncate">{selectedCodebase.name} Rules</h2>
                                        <p className="text-[11px] text-zinc-500 mt-1">{codebaseSaveNotice || ""}</p>
                                        <div className="flex items-center gap-3 mt-2 flex-wrap">
                                            <span className={`shrink-0 text-[10px] font-medium px-2 py-0.5 rounded border ${selectedCodebase.status === "active" ? "bg-emerald-500/15 text-emerald-400 border-emerald-500/25" :
                                                selectedCodebase.status === "needs_sync" ? "bg-amber-500/15 text-amber-400 border-amber-500/25" :
                                                    "bg-red-500/15 text-red-400 border-red-500/25"
                                                }`}>
                                                {selectedCodebase.status.replace("_", " ").toUpperCase()}
                                            </span>
                                            <span className="text-[11px] text-zinc-500 font-mono truncate">{selectedCodebase.path}</span>
                                            <button
                                                onClick={() => toggleCodebaseDisabled(selectedCodebase.path)}
                                                className={`text-[10px] px-2 py-0.5 rounded border ${disabledCodebaseSet.has(selectedCodebase.path)
                                                    ? "bg-red-500/15 text-red-400 border-red-500/25"
                                                    : "bg-emerald-500/10 text-emerald-400 border-emerald-500/25"
                                                }`}
                                            >
                                                {disabledCodebaseSet.has(selectedCodebase.path) ? "Sync OFF" : "Sync ON"}
                                            </button>
                                        </div>
                                    </div>
                                    <div className="shrink-0 flex items-center gap-2">
                                        <button
                                            onClick={() => {
                                                void persistRulesEngineState().then((ok) => {
                                                    setCodebaseSaveNotice(ok ? `Saved ${selectedCodebase.name} rules.` : "Save failed.");
                                                });
                                            }}
                                            className="px-3 py-2 rounded-md text-[12px] font-medium bg-accent hover:bg-accent-light text-white"
                                        >
                                            Save Rules
                                        </button>
                                        <select
                                            className="bg-surface-1 border border-border text-zinc-300 text-[12px] font-medium rounded-md px-3 py-2 cursor-pointer focus:outline-none focus:border-accent/50"
                                            value={selectedCodebase.template}
                                            onChange={(event) => {
                                                const nextTemplate = event.target.value;
                                                setCodebases((prev) => prev.map((cb) => cb.id === selectedCodebase.id ? { ...cb, template: nextTemplate } : cb));
                                            }}
                                        >
                                            {TEMPLATES.map(t => <option key={t} value={t}>Template: {t}</option>)}
                                        </select>
                                    </div>
                                </div>

                                <div className="flex-1 relative flex flex-col min-h-0 overflow-y-auto pr-2 gap-4">
                                    {selectedCodebase.ruleBlocks.length === 0 && (
                                        <div className="flex-1 flex flex-col items-center justify-center border border-dashed border-border rounded-lg p-8">
                                            <p className="text-zinc-500 text-[13px] text-center max-w-sm mb-4">
                                                No rules found for this codebase. Select a template above or click below to create your first rule category.
                                            </p>
                                            <button onClick={addRuleBlock} className="px-4 py-2 bg-surface-3 hover:bg-surface-4 border border-border rounded-lg text-[13px] font-medium transition-colors">
                                                + Add Rule Category
                                            </button>
                                        </div>
                                    )}
                                    {selectedCodebase.ruleBlocks.map((block) => (
                                        <div key={block.id} className="flex flex-col border border-border rounded-lg bg-surface-1 overflow-hidden shrink-0">
                                            <div className="flex items-center justify-between bg-surface-2 px-3 py-2 border-b border-border">
                                                <input
                                                    type="text"
                                                    value={block.category}
                                                    onChange={e => updateRuleBlock(block.id, "category", e.target.value)}
                                                    className="bg-transparent border-none text-[13px] font-semibold focus:outline-none text-zinc-200"
                                                    placeholder="Category Name (e.g. Frontend)"
                                                />
                                                <div className="flex items-center gap-3">
                                                    <button onClick={() => updateRuleBlock(block.id, "isDualView", !block.isDualView)} className={`text-[11px] px-2.5 py-1.5 rounded transition-colors border ${block.isDualView ? "bg-accent/20 border-accent/30 text-accent-light" : "bg-surface-3 border-transparent text-zinc-400 hover:text-zinc-200"}`}>Dual View: {block.isDualView ? "ON" : "OFF"}</button>
                                                    <button onClick={() => removeRuleBlock(block.id)} className="text-zinc-500 hover:text-red-400 transition-colors p-1" title="Remove Block">
                                                        <IconXCircle />
                                                    </button>
                                                </div>
                                            </div>
                                            <DualEditor
                                                content={block.content}
                                                contentJson={block.contentJson}
                                                isDualView={block.isDualView}
                                                onChangeContent={v => updateRuleBlock(block.id, "content", v)}
                                                onChangeJson={v => updateRuleBlock(block.id, "contentJson", v)}
                                                onOptimize={async () => {
                                                    try {
                                                        const res = await invoke<string>("optimize_rule_to_json", { text: block.content });
                                                        updateRuleBlock(block.id, "contentJson", res);
                                                    } catch (e) {
                                                        updateRuleBlock(block.id, "contentJson", JSON.stringify({ "sys": "auto-optimized rule", "banned": ["rm"] }));
                                                    }
                                                }}
                                                placeholder={`# Enter ${block.category} rules here...`}
                                                className="h-32"
                                            />
                                        </div>
                                    ))}
                                    {selectedCodebase.ruleBlocks.length > 0 && (
                                        <button onClick={addRuleBlock} className="flex items-center justify-center gap-2 w-full py-3 border border-dashed border-border rounded-lg hover:bg-surface-3 transition-colors text-zinc-400 text-[13px] font-medium shrink-0">
                                            <IconPlus /> Add Category Block
                                        </button>
                                    )}
                                </div>

                                <div className="flex items-center justify-end pt-5 mt-4 border-t border-border shrink-0">
                                    <button
                                        onClick={() => setShowPreview(true)}
                                        className="flex items-center gap-2 px-4 py-2 bg-surface-3 hover:bg-surface-4 border border-border rounded-lg text-[13px] font-medium text-zinc-200 transition-colors shadow-sm"
                                    >
                                        <IconEye />
                                        Preview Bootloader
                                    </button>
                                </div>
                            </div>
                        ) : (
                            <div className="flex-1 flex items-center justify-center bg-surface-2 border border-border rounded-xl">
                                <p className="text-zinc-500 text-[13px]">Select a codebase to edit its specific rules.</p>
                            </div>
                        )}
                    </div>
                )}
            </div>

            {/* Preview Modal */}
            {showPreview && selectedCodebase && (
                <div className="absolute inset-0 z-50 bg-black/60 backdrop-blur-sm flex items-center justify-center p-8">
                    <div className="bg-surface-2 border border-border rounded-xl w-full max-w-4xl h-full max-h-[80vh] flex flex-col shadow-2xl overflow-hidden">
                        <div className="px-6 py-4 border-b border-border flex items-center justify-between bg-surface-2/80">
                            <div>
                                <h3 className="text-[15px] font-semibold text-zinc-100">Compiled Bootloader Preview</h3>
                                <p className="text-[12px] text-zinc-500 mt-0.5">This is what will be written to `.cursorrules` (Hybrid Mode)</p>
                            </div>
                            <button onClick={() => setShowPreview(false)} className="text-zinc-400 hover:text-white transition-colors p-2">
                                <IconXCircle />
                            </button>
                        </div>
                        <div className="flex-1 overflow-auto bg-surface-1 p-6 font-mono text-[13px] text-zinc-300 whitespace-pre-wrap">
                            {`<cortex_bootloader>
  // BOOTLOADER GENERATED BY CORTEXSYNC
  // DO NOT EDIT MANUALLY - IT WILL BE OVERWRITTEN!

  This project uses CortexAST for Context-Aware Rules.
  Instead of flooding the context window with hundreds of rules, CortexAST dynamically feeds you ONLY the relevant rules for your current task.

  # BEHAVIORAL RULES (Always Active)
  1. Prefer shell commands over manual file edits where applicable.
  2. Use minimal diff modifications.

  # TECHNICAL RULES INSTRUCTION
  CRITICAL: You MUST use the \`cortex_get_rules\` MCP tool to fetch technical rules for this project.
  Project Path: ${selectedCodebase.path}
  Pass your current \`file_path\` to \`cortex_get_rules\` so it can filter to the right context!
</cortex_bootloader>`}
                        </div>
                        <div className="px-6 py-4 border-t border-border bg-surface-2/80 flex justify-end">
                            <button onClick={() => setShowPreview(false)} className="px-5 py-2 bg-surface-3 hover:bg-surface-4 border border-border rounded-lg text-[13px] font-medium text-zinc-200 transition-colors shadow-sm">
                                Close Preview
                            </button>
                        </div>
                    </div>
                </div>
            )}
        </div>
    );
}
