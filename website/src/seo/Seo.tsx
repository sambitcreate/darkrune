import { useEffect } from "react";
import { useLocation } from "react-router-dom";
import {
  OG_IMAGE_ALT,
  OG_IMAGE_HEIGHT,
  OG_IMAGE_TYPE,
  OG_IMAGE_URL,
  OG_IMAGE_WIDTH,
  canonicalUrl,
  getRouteSeo,
  jsonLdForRoute,
  robotsContent,
} from "./routes";

function upsertMeta(attr: "name" | "property", key: string, content: string) {
  let el = document.head.querySelector(`meta[${attr}="${CSS.escape(key)}"]`);
  if (!el) {
    el = document.createElement("meta");
    el.setAttribute(attr, key);
    document.head.appendChild(el);
  }
  el.setAttribute("content", content);
}

function upsertLink(rel: string, href: string) {
  let el = document.head.querySelector(`link[rel="${rel}"]`);
  if (!el) {
    el = document.createElement("link");
    el.setAttribute("rel", rel);
    document.head.appendChild(el);
  }
  el.setAttribute("href", href);
}

function removeLink(rel: string) {
  document.head.querySelector(`link[rel="${rel}"]`)?.remove();
}

function syncJsonLd(blocks: Record<string, unknown>[]) {
  for (const old of document.head.querySelectorAll('script[data-seo="jsonld"]')) {
    old.remove();
  }
  for (const block of blocks) {
    const script = document.createElement("script");
    script.type = "application/ld+json";
    script.dataset.seo = "jsonld";
    script.textContent = JSON.stringify(block);
    document.head.appendChild(script);
  }
}

export function Seo() {
  const { pathname } = useLocation();

  useEffect(() => {
    const route = getRouteSeo(pathname);
    const canonical = canonicalUrl(route.canonicalPath);
    document.title = route.title;
    upsertMeta("name", "description", route.description);
    upsertMeta("name", "robots", robotsContent(route));
    if (route.noindex) {
      removeLink("canonical");
    } else {
      upsertLink("canonical", canonical);
    }
    upsertMeta("property", "og:title", route.ogTitle);
    upsertMeta("property", "og:description", route.ogDescription);
    upsertMeta("property", "og:url", canonical);
    upsertMeta("property", "og:image", OG_IMAGE_URL);
    upsertMeta("property", "og:image:secure_url", OG_IMAGE_URL);
    upsertMeta("property", "og:image:type", OG_IMAGE_TYPE);
    upsertMeta("property", "og:image:width", String(OG_IMAGE_WIDTH));
    upsertMeta("property", "og:image:height", String(OG_IMAGE_HEIGHT));
    upsertMeta("property", "og:image:alt", OG_IMAGE_ALT);
    upsertMeta("property", "og:locale", "en_US");
    upsertMeta("name", "twitter:url", canonical);
    upsertMeta("name", "twitter:title", route.ogTitle);
    upsertMeta("name", "twitter:description", route.ogDescription);
    upsertMeta("name", "twitter:image", OG_IMAGE_URL);
    upsertMeta("name", "twitter:image:alt", OG_IMAGE_ALT);
    syncJsonLd(jsonLdForRoute(route));
  }, [pathname]);

  return null;
}
