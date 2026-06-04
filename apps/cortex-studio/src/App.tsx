import { useEffect } from "react";
import { HashRouter, Navigate, Route, Routes } from "react-router-dom";
import Layout from "./components/Layout";
import SettingsPage from "./pages/SettingsPage";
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
          <Route index element={<Navigate to="/work" replace />} />

          {/* ── Work ────────────────────────────────── */}
          <Route path="/work" element={<WorkPage />} />

          {/* ── Settings ─────────────────────────────── */}
          <Route path="/settings" element={<SettingsPage />} />
        </Route>
      </Routes>
    </HashRouter>
  );
}
