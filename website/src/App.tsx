import { Navigate, Route, Routes } from "react-router-dom";
import { Layout } from "./components/Layout";
import { AgentsPage } from "./pages/AgentsPage";
import { ChangelogPage } from "./pages/ChangelogPage";
import { ComparePage } from "./pages/ComparePage";
import { DocsPage } from "./pages/DocsPage";
import { HomePage } from "./pages/HomePage";
import { NotFoundPage } from "./pages/NotFoundPage";

export function App() {
  return (
    <Routes>
      <Route element={<Layout />}>
        <Route path="/" element={<HomePage />} />
        <Route path="/docs" element={<DocsPage />} />
        <Route path="/compare" element={<ComparePage />} />
        <Route path="/changelog" element={<ChangelogPage />} />
        <Route path="/releases" element={<Navigate to="/changelog" replace />} />
        <Route path="/agents" element={<AgentsPage />} />
        <Route path="*" element={<NotFoundPage />} />
      </Route>
    </Routes>
  );
}
