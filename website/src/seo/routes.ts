import appFacts from "../data/app-facts.json";
import { COMPARISON_LAST_CHECKED } from "../data/comparison";
import { DARKROOM_MEDIA } from "../data/media";
import { LATEST_RELEASE, REPO_URL, formatBytes } from "../data/releases";
import { FAQ_ITEMS } from "./faq";
import {
  LICENSE_URL,
  OG_IMAGE_ALT,
  OG_IMAGE_HEIGHT,
  OG_IMAGE_TYPE,
  OG_IMAGE_URL,
  OG_IMAGE_WIDTH,
} from "./site.config";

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
  const fileSize = dmg?.sizeBytes ? formatBytes(dmg.sizeBytes) : undefined;
  return {
    "@context": "https://schema.org",
    "@type": "SoftwareApplication",
    name: "Darkrune",
    description: route.description,
    applicationCategory: "MultimediaApplication",
    applicationSubCategory: "PhotoEditor",
    operatingSystem: `macOS ${minMacOS}`,
    processorRequirements: "Apple Silicon",
    offers: {
      "@type": "Offer",
      price: "0",
      priceCurrency: "USD",
    },
    isAccessibleForFree: true,
    license: LICENSE_URL,
    softwareVersion: LATEST_RELEASE.version,
    datePublished: LATEST_RELEASE.publishedAt.slice(0, 10),
    releaseNotes: `${SITE_URL}/changelog#${LATEST_RELEASE.tag}`,
    downloadUrl: dmg?.url ?? `${REPO_URL}/releases/tag/${LATEST_RELEASE.tag}`,
    ...(fileSize ? { fileSize } : {}),
    url: `${SITE_URL}/`,
    image: OG_IMAGE_URL,
    screenshot: DARKROOM_MEDIA.default.url,
    sameAs: [REPO_URL],
  };
}

function websiteLd(): Record<string, unknown> {
  return {
    "@context": "https://schema.org",
    "@type": "WebSite",
    name: "Darkrune",
    description: HOME_DESCRIPTION,
    inLanguage: "en-US",
    url: `${SITE_URL}/`,
    publisher: {
      "@type": "Organization",
      name: "Darkrune",
      url: `${SITE_URL}/`,
      logo: `${SITE_URL}/favicon-192.png`,
      sameAs: [REPO_URL],
    },
  };
}

function webPageLd(route: RouteSeo): Record<string, unknown> {
  const dateModified =
    route.canonicalPath === "/changelog"
      ? LATEST_RELEASE.publishedAt.slice(0, 10)
      : route.canonicalPath === "/compare"
        ? COMPARISON_LAST_CHECKED
        : undefined;
  return {
    "@context": "https://schema.org",
    "@type": "WebPage",
    name: route.title,
    description: route.description,
    url: canonicalUrl(route.canonicalPath),
    inLanguage: "en-US",
    ...(dateModified ? { dateModified } : {}),
    isPartOf: {
      "@type": "WebSite",
      name: "Darkrune",
      url: `${SITE_URL}/`,
    },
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
  return [webPageLd(route), breadcrumbLd(route)];
}

export function robotsContent(route: RouteSeo): string {
  if (route.noindex) return "noindex, follow";
  return "index, follow, max-image-preview:large, max-snippet:-1, max-video-preview:-1";
}

export { OG_IMAGE_ALT, OG_IMAGE_HEIGHT, OG_IMAGE_TYPE, OG_IMAGE_URL, OG_IMAGE_WIDTH };
