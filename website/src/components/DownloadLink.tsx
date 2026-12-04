import type { ReactNode } from "react";

interface DownloadLinkProps {
  href: string;
  className?: string;
  children: ReactNode;
}

function relFor(href: string, extra?: string): string | undefined {
  const parts: string[] = [];
  if (href.startsWith("/download")) parts.push("nofollow");
  if (extra) parts.push(extra);
  return parts.length ? parts.join(" ") : undefined;
}

/** Anchor that marks site download shortcuts as nofollow (they 302 to GitHub). */
export function DownloadLink({ href, className, children }: DownloadLinkProps) {
  return (
    <a href={href} className={className} rel={relFor(href)}>
      {children}
    </a>
  );
}
