import { useEffect } from "react";
import { HashRouter, Navigate, Route, Routes } from "react-router-dom";
import Layout from "./components/Layout";
import BrainPage from "./pages/BrainPage";
import ChronosPage from "./pages/ChronosPage";
import TimelinePage from "./pages/TimelinePage";
import DashboardPage from "./pages/DashboardPage";
import ByCodebasePage from "./pages/ByCodebasePage";
import ByDevicePage from "./pages/ByDevicePage";
import TopicsPage from "./pages/TopicsPage";
// Removed GlobalRulesPage since RulesEngine supersedes it
import ToolStatsPage from "./pages/ToolStatsPage";
import FullSyncPage from "./pages/FullSyncPage";
import ImportExportPage from "./pages/ImportExportPage";
import CodebasesPage from "./pages/CodebasesPage";
import AstOverviewPage from "./pages/ast/Overview";
import AstManagerPage from "./pages/ast/AstManager";
import CodebaseSyncPage from "./pages/ast/CodebaseSync";
import RulesEnginePage from "./pages/ast/RulesEngine";
import SettingsPage from "./pages/SettingsPage";
import IdeSettingsPage from "./pages/IdeSettingsPage";
import ProjectMapPage from "./pages/ProjectMapPage";
import CodeIndexPage from "./pages/CodeIndexPage";
import FleetPage from "./pages/FleetPage";
import ManualChatPage from "./pages/ManualChatPage";
import ChatSettingsPage from "./pages/ChatSettingsPage";
import WorkPage from "./pages/work/WorkPage";

type CortexSyncEventDetail = {
  type: string;
  [key: string]: unknown;
};

export default function App() {
  useEffect(() => {
    const source = new EventSource("http://127.0.0.1:47474/api/events");

    const forwardEvent = (event: MessageEvent<string>) => {
      try {
        const detail = JSON.parse(event.data) as CortexSyncEventDetail;
        window.dispatchEvent(new CustomEvent<CortexSyncEventDetail>("cortex-sync-event", { detail }));
      } catch {
        // Ignore malformed SSE payloads so the UI stream stays resilient.
      }
    };

    source.addEventListener("MemoryUpdated", forwardEvent);
    source.addEventListener("RuleUpdated", forwardEvent);
    source.addEventListener("ChronosCheckpointCreated", forwardEvent);
    source.addEventListener("ChatHistoryUpdated", forwardEvent);
    source.addEventListener("QueueUpdated", forwardEvent);
    source.addEventListener("TopicUpdated", forwardEvent);
    source.addEventListener("WorkProjectUpdated", forwardEvent);
    source.addEventListener("WorkTaskUpdated", forwardEvent);
    source.addEventListener("WorkDocUpdated", forwardEvent);
    source.addEventListener("WorkAttachmentUpdated", forwardEvent);
    source.addEventListener("WorkLinkUpdated", forwardEvent);
    source.addEventListener("WorkCommentUpdated", forwardEvent);
    source.addEventListener("WorkEventAppended", forwardEvent);

    return () => {
      source.close();
    };
  }, []);

  return (
    <HashRouter>
      <Routes>
        <Route element={<Layout />}>
          <Route index element={<Navigate to="/dashboard" replace />} />

          {/* ── Cortex Memory ───────────────────────────── */}
          <Route path="/dashboard" element={<DashboardPage />} />
          <Route path="/brain" element={<BrainPage />} />
          <Route path="/chronos" element={<ChronosPage />} />
          <Route path="/timeline" element={<TimelinePage />} />
          <Route path="/topics" element={<TopicsPage />} />
          <Route path="/codebase" element={<ByCodebasePage />} />
          <Route path="/device" element={<ByDevicePage />} />

          {/* ── Data ────────────────────────────────────── */}
          <Route path="/projects" element={<ProjectMapPage />} />
          <Route path="/full-sync" element={<FullSyncPage />} />
          <Route path="/import-export" element={<ImportExportPage />} />
          <Route path="/codebases" element={<CodebasesPage />} />

          {/* ── AST Orchestration ───────────────────────── */}
          <Route path="/ast/overview" element={<AstOverviewPage />} />
          <Route path="/ast/manager" element={<AstManagerPage />} />
          <Route path="/ast/codebase-sync" element={<CodebaseSyncPage />} />
          <Route path="/ast/rules" element={<RulesEnginePage />} />
          <Route path="/tool-stats" element={<ToolStatsPage />} />
          <Route path="/code-index" element={<CodeIndexPage />} />

          {/* ── Work ────────────────────────────────── */}
          <Route path="/work" element={<WorkPage />} />

          {/* ── Fleet ───────────────────────────────── */}
          <Route path="/fleet" element={<FleetPage />} />

          {/* ── Prompt Workspace ───────────────────── */}
          <Route path="/chat" element={<ManualChatPage />} />
          <Route path="/chat/settings" element={<ChatSettingsPage />} />

          {/* ── Settings ─────────────────────────────── */}
          <Route path="/settings" element={<SettingsPage />} />
          <Route path="/ide-settings" element={<IdeSettingsPage />} />
        </Route>
      </Routes>
    </HashRouter>
  );
}
