import { BrowserRouter, Navigate, Route, Routes } from "react-router-dom";
import { Layout } from "./components/Layout";
import { HomePage } from "./pages/HomePage";
import { DocsPage } from "./pages/DocsPage";
import { ComparePage } from "./pages/ComparePage";
import { ChangelogPage } from "./pages/ChangelogPage";
import { AgentsPage } from "./pages/AgentsPage";
import { NotFoundPage } from "./pages/NotFoundPage";

export function App() {
  return (
    <BrowserRouter>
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
    </BrowserRouter>
  );
}
