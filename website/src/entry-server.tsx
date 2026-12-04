import { renderToString } from "react-dom/server";
import { StaticRouter } from "react-router-dom";
import { App } from "./App";
import {
  PRERENDER_ROUTES,
  type RouteSeo,
  canonicalUrl,
  getRouteSeo,
  jsonLdForRoute,
  robotsContent,
} from "./seo/routes";

export { PRERENDER_ROUTES, robotsContent };

export interface RenderResult {
  html: string;
  seo: RouteSeo;
  canonical: string;
  jsonLd: Record<string, unknown>[];
}

export function render(url: string): RenderResult {
  const pathname = url.split("?")[0] || "/";
  const seo = getRouteSeo(pathname);
  const html = renderToString(
    <StaticRouter location={pathname}>
      <App />
    </StaticRouter>
  );
  return {
    html,
    seo,
    canonical: canonicalUrl(seo.canonicalPath),
    jsonLd: jsonLdForRoute(seo),
  };
}
