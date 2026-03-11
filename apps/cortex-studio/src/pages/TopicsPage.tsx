import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export interface FrontendTopicEntry {
    id: string;
    title: string;
    source: string;
    timestamp: string;
    messages: Array<{ role: string; content: string }>;
}

export default function TopicsPage() {
    const [topics, setTopics] = useState<FrontendTopicEntry[]>([]);
    const [loading, setLoading] = useState(true);
    const [selectedTopicId, setSelectedTopicId] = useState<string | null>(null);

    useEffect(() => {
        invoke<FrontendTopicEntry[]>("get_topics")
            .then((data) => {
                setTopics(data);
                if (data.length > 0) {
                    setSelectedTopicId(data[0].id);
                }
            })
            .catch((err) => console.error("Failed to load topics", err))
            .finally(() => setLoading(false));
    }, []);

    const selectedTopic = topics.find((t) => t.id === selectedTopicId);

    if (loading) {
        return (
            <div className="px-6 py-5 text-[13px] text-zinc-500 animate-fade-in">
                Loading topics...
            </div>
        );
    }

    // If no topics
    if (topics.length === 0) {
        return (
            <div className="px-6 py-5 animate-fade-in space-y-7 max-w-2xl">
                <div>
                    <h1 className="text-lg font-semibold text-zinc-100">Conversations & Topics</h1>
                    <p className="text-[13px] text-zinc-500 mt-0.5">
                        Sync history from non-codebase clients (Claude Desktop, Web Browsers).
                    </p>
                </div>
                <div className="bg-surface-2 border border-border text-center rounded-xl p-8">
                    <p className="text-sm text-zinc-400">No topics synced yet.</p>
                    <p className="text-[12px] text-zinc-500 mt-2">
                        Topics from Claude Desktop or Web Extensions will appear here.
                    </p>
                </div>
            </div>
        );
    }

    return (
        <div className="flex h-full animate-fade-in overflow-hidden">
            {/* ── Left Pane: Topic List ────────────────────────────────────────────── */}
            <div className="w-80 border-r border-border bg-surface-1 flex flex-col shrink-0">
                <div className="p-4 border-b border-border">
                    <h1 className="text-base font-semibold text-zinc-100">Conversations</h1>
                    <p className="text-[12px] text-zinc-500 mt-0.5">Non-codebase topics</p>
                </div>
                <div className="flex-1 overflow-y-auto scrollbar-thin p-2 space-y-1">
                    {topics.map((t) => (
                        <button
                            key={t.id}
                            onClick={() => setSelectedTopicId(t.id)}
                            className={[
                                "w-full text-left px-3 py-2.5 rounded-lg transition-colors border",
                                selectedTopicId === t.id
                                    ? "bg-accent-muted border-accent/30"
                                    : "bg-transparent border-transparent hover:bg-surface-3",
                            ].join(" ")}
                        >
                            <div className="flex items-center justify-between mb-1">
                                <span className="text-[11px] font-mono text-zinc-500 px-1.5 py-0.5 rounded bg-surface-2 border border-border">
                                    {t.source}
                                </span>
                                <span className="text-[10px] text-zinc-600">
                                    {new Date(t.timestamp).toLocaleDateString()}
                                </span>
                            </div>
                            <h3
                                className={[
                                    "text-[13px] font-medium truncate leading-tight",
                                    selectedTopicId === t.id ? "text-accent" : "text-zinc-200",
                                ].join(" ")}
                            >
                                {t.title}
                            </h3>
                        </button>
                    ))}
                </div>
            </div>

            {/* ── Right Pane: Topic Messages ─────────────────────────────────────── */}
            <div className="flex-1 flex flex-col min-w-0 bg-surface-0">
                {selectedTopic ? (
                    <>
                        <div className="p-4 border-b border-border bg-surface-1 shrink-0">
                            <h2 className="text-lg font-semibold text-zinc-100 truncate">
                                {selectedTopic.title}
                            </h2>
                            <p className="text-[12px] text-zinc-500 font-mono mt-1">
                                {new Date(selectedTopic.timestamp).toLocaleString()} · {selectedTopic.messages.length} messages
                            </p>
                        </div>
                        <div className="flex-1 overflow-y-auto scrollbar-thin p-6 space-y-6">
                            {selectedTopic.messages.map((msg, i) => (
                                <div
                                    key={i}
                                    className={[
                                        "flex flex-col max-w-[85%]",
                                        msg.role === "user" ? "ml-auto items-end" : "mr-auto items-start",
                                    ].join(" ")}
                                >
                                    <span className="text-[10px] text-zinc-500 font-mono uppercase tracking-widest mb-1.5 px-1">
                                        {msg.role}
                                    </span>
                                    <div
                                        className={[
                                            "p-3.5 rounded-2xl text-[13px] leading-relaxed",
                                            msg.role === "user"
                                                ? "bg-accent/10 border border-accent/20 text-zinc-200"
                                                : "bg-surface-2 border border-border text-zinc-300",
                                        ].join(" ")}
                                    >
                                        {/* Keep the topic viewer plain-text so logs stay readable and deterministic. */}
                                        <div className="whitespace-pre-wrap font-sans">{msg.content}</div>
                                    </div>
                                </div>
                            ))}
                        </div>
                    </>
                ) : (
                    <div className="flex-1 flex items-center justify-center text-zinc-500 text-sm">
                        Select a topic to view messages.
                    </div>
                )}
            </div>
        </div>
    );
}
