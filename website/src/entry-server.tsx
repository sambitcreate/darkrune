import { renderToString } from "react-dom/server";
import { StaticRouter } from "react-router-dom";
import { App } from "./App";
import {
  OG_IMAGE_ALT,
  OG_IMAGE_HEIGHT,
  OG_IMAGE_TYPE,
  OG_IMAGE_URL,
  OG_IMAGE_WIDTH,
  PRERENDER_ROUTES,
  type RouteSeo,
  canonicalUrl,
  getRouteSeo,
  jsonLdForRoute,
  robotsContent,
} from "./seo/routes";

export {
  OG_IMAGE_ALT,
  OG_IMAGE_HEIGHT,
  OG_IMAGE_TYPE,
  OG_IMAGE_URL,
  OG_IMAGE_WIDTH,
  PRERENDER_ROUTES,
  robotsContent,
};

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
