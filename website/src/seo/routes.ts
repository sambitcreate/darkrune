import appFacts from "../data/app-facts.json";
import { LATEST_RELEASE, REPO_URL } from "../data/releases";
import { FAQ_ITEMS } from "./faq";
import { LICENSE_URL, OG_IMAGE_ALT, OG_IMAGE_URL } from "./site.config";

export const SITE_URL = "https://darkrune.app";

export interface Breadcrumb {
  name: string;
  path: string;
}

export interface RouteSeo {
  path: string;
  title: string;
  description: string;
  ogTitle: string;
  ogDescription: string;
  canonicalPath: string;
  noindex?: boolean;
  breadcrumbs: Breadcrumb[];
}

const looks = appFacts.builtinLooksCount;
const minMacOS = appFacts.minMacOS;

const HOME_TITLE = "Darkrune: Free, Open-Source RAW Photo Editor for Mac";
const HOME_DESCRIPTION = `Darkrune is a free, open-source RAW photo editor and analog studio for Apple Silicon Macs. Studio color, ${looks} Analog Looks, AI masking, and MCP agent support.`;

const ROUTES: Record<string, RouteSeo> = {
  "/": {
    path: "/",
    title: HOME_TITLE,
    description: HOME_DESCRIPTION,
    ogTitle: HOME_TITLE,
    ogDescription: HOME_DESCRIPTION,
    canonicalPath: "/",
    breadcrumbs: [{ name: "Home", path: "/" }],
  },
  "/docs": {
    path: "/docs",
    title: "Darkrune Docs: RAW Editing, Analog Looks, Masks, Export",
    description:
      "Learn how Darkrune handles non-destructive RAW editing, color grading, Analog Looks, layers, AI masks, folders, 16-bit export, and AI agent automation.",
    ogTitle: "Darkrune Docs: RAW Editing, Analog Looks, Masks, Export",
    ogDescription:
      "Learn how Darkrune handles non-destructive RAW editing, color grading, Analog Looks, layers, AI masks, folders, 16-bit export, and AI agent automation.",
    canonicalPath: "/docs",
    breadcrumbs: [
      { name: "Home", path: "/" },
      { name: "Docs", path: "/docs" },
    ],
  },
  "/compare": {
    path: "/compare",
    title: "Darkrune vs Capture One & Lightroom: Honest Comparison",
    description:
      "Side-by-side comparison of Darkrune, Capture One Pro, and Adobe Lightroom covering pricing, offline privacy, speed, color, AI masks, export, and current gaps.",
    ogTitle: "Darkrune vs Capture One & Lightroom: Honest Comparison",
    ogDescription:
      "Side-by-side comparison of Darkrune, Capture One Pro, and Adobe Lightroom covering pricing, offline privacy, speed, color, AI masks, export, and current gaps.",
    canonicalPath: "/compare",
    breadcrumbs: [
      { name: "Home", path: "/" },
      { name: "Compare", path: "/compare" },
    ],
  },
  "/agents": {
    path: "/agents",
    title: "Connect AI Agents to Darkrune: MCP Server & CLI",
    description:
      "Connect Claude, Antigravity, or any MCP client to Darkrune, or script batch edits with the dr CLI. Includes 30-second setup, all 19 tools, and live undo.",
    ogTitle: "Connect AI Agents to Darkrune: MCP Server & CLI",
    ogDescription:
      "Connect Claude, Antigravity, or any MCP client to Darkrune, or script batch edits with the dr CLI. Includes 30-second setup, all 19 tools, and live undo.",
    canonicalPath: "/agents",
    breadcrumbs: [
      { name: "Home", path: "/" },
      { name: "Agents", path: "/agents" },
    ],
  },
  "/changelog": {
    path: "/changelog",
    title: "Darkrune Changelog and macOS Release Notes",
    description:
      "Every Darkrune macOS release with full release notes, signed Apple Silicon DMG downloads, and SHA-256 checksums, synced directly from GitHub Releases.",
    ogTitle: "Darkrune Changelog and macOS Release Notes",
    ogDescription:
      "Every Darkrune macOS release with full release notes, signed Apple Silicon DMG downloads, and SHA-256 checksums, synced directly from GitHub Releases.",
    canonicalPath: "/changelog",
    breadcrumbs: [
      { name: "Home", path: "/" },
      { name: "Changelog", path: "/changelog" },
    ],
  },
};

const NOT_FOUND: RouteSeo = {
  path: "/404",
  title: "Page not found | Darkrune",
  description:
    "This page does not exist on darkrune.app. Visit Home, Docs, Compare, Agents, or Changelog.",
  ogTitle: "Page not found | Darkrune",
  ogDescription: "This page does not exist on darkrune.app.",
  canonicalPath: "/404",
  noindex: true,
  breadcrumbs: [],
};

export const PRERENDER_ROUTES: { pathname: string; outFile: string }[] = [
  { pathname: "/", outFile: "index.html" },
  { pathname: "/docs", outFile: "docs.html" },
  { pathname: "/compare", outFile: "compare.html" },
  { pathname: "/agents", outFile: "agents.html" },
  { pathname: "/changelog", outFile: "changelog.html" },
  { pathname: "/__not-found", outFile: "404.html" },
];

export const INDEXABLE_PATHS = ["/", "/docs", "/compare", "/agents", "/changelog"] as const;

function normalizePath(pathname: string): string {
  if (!pathname) return "/";
  const trimmed = pathname.split("?")[0].split("#")[0];
  if (trimmed.length > 1 && trimmed.endsWith("/")) {
    return trimmed.slice(0, -1);
  }
  return trimmed || "/";
}

export function getRouteSeo(pathname: string): RouteSeo {
  const path = normalizePath(pathname);
  if (path === "/__not-found" || path === "/404") return NOT_FOUND;
  return ROUTES[path] ?? NOT_FOUND;
}

export function canonicalUrl(path: string): string {
  if (path === "/") return `${SITE_URL}/`;
  return `${SITE_URL}${path}`;
}

function softwareApplicationLd(route: RouteSeo): Record<string, unknown> {
  const dmg = LATEST_RELEASE.assets.dmg;
  return {
    "@context": "https://schema.org",
    "@type": "SoftwareApplication",
    name: "Darkrune",
    description: route.description,
    applicationCategory: "MultimediaApplication",
    operatingSystem: `macOS ${minMacOS}`,
    offers: {
      "@type": "Offer",
      price: "0",
      priceCurrency: "USD",
    },
    isAccessibleForFree: true,
    license: LICENSE_URL,
    softwareVersion: LATEST_RELEASE.version,
    downloadUrl: dmg?.url ?? `${REPO_URL}/releases/tag/${LATEST_RELEASE.tag}`,
    url: `${SITE_URL}/`,
    image: OG_IMAGE_URL,
    codeRepository: REPO_URL,
    sameAs: [REPO_URL],
  };
}

function websiteLd(): Record<string, unknown> {
  return {
    "@context": "https://schema.org",
    "@type": "WebSite",
    name: "Darkrune",
    url: `${SITE_URL}/`,
  };
}

function faqPageLd(): Record<string, unknown> {
  return {
    "@context": "https://schema.org",
    "@type": "FAQPage",
    mainEntity: FAQ_ITEMS.map((item) => ({
      "@type": "Question",
      name: item.question,
      acceptedAnswer: {
        "@type": "Answer",
        text: item.answer,
      },
    })),
  };
}

function breadcrumbLd(route: RouteSeo): Record<string, unknown> {
  return {
    "@context": "https://schema.org",
    "@type": "BreadcrumbList",
    itemListElement: route.breadcrumbs.map((crumb, index) => ({
      "@type": "ListItem",
      position: index + 1,
      name: crumb.name,
      item: canonicalUrl(crumb.path),
    })),
  };
}

export function jsonLdForRoute(route: RouteSeo): Record<string, unknown>[] {
  if (route.noindex) return [];
  if (route.canonicalPath === "/") {
    return [websiteLd(), softwareApplicationLd(route), faqPageLd()];
  }
  return [breadcrumbLd(route)];
}

export function robotsContent(route: RouteSeo): string {
  if (route.noindex) return "noindex, follow";
  return "index, follow, max-image-preview:large";
}

export { OG_IMAGE_ALT, OG_IMAGE_URL };
