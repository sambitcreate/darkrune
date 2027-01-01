import type { MouseEventHandler, ReactNode } from "react";

interface DownloadLinkProps {
  href: string;
  className?: string;
  onClick?: MouseEventHandler<HTMLAnchorElement>;
  children: ReactNode;
}

/** Marks site download shortcut links as nofollow (they 302 redirect to GitHub Releases). */
export function DownloadLink({ href, className, onClick, children }: DownloadLinkProps) {
  const rel = href.startsWith("/download") ? "nofollow" : undefined;
  return (
    <a href={href} className={className} rel={rel} onClick={onClick}>
      {children}
    </a>
  );
}
