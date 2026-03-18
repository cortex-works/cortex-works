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

export default function App() {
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

          {/* ── Fleet ───────────────────────────────── */}
          <Route path="/fleet" element={<FleetPage />} />

          {/* ── Settings ─────────────────────────────── */}
          <Route path="/settings" element={<SettingsPage />} />
          <Route path="/ide-settings" element={<IdeSettingsPage />} />
        </Route>
      </Routes>
    </HashRouter>
  );
}
