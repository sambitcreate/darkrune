import { HOMEBREW_INSTALL } from "../seo/site.config";
import { DownloadLink } from "./DownloadLink";

interface InstallBlockProps {
  heading?: "h2" | "h3";
}

export function InstallBlock({ heading = "h2" }: InstallBlockProps) {
  const Heading = heading;
  return (
    <div className="install-block">
      <Heading>Install</Heading>
      <p>
        Two supported ways to get Darkrune on an Apple Silicon Mac. After install, Sparkle
        checks for updates once a day. Approve an update when prompted, or choose Darkrune
        &gt; Check for Updates…. Disable checks with <code>DARKRUNE_DISABLE_UPDATER=1</code>.
      </p>
      <ol>
        <li>
          <DownloadLink href="/download/macos">Download the signed DMG</DownloadLink>, open it, and
          drag Darkrune into Applications.
        </li>
        <li>
          Or install with Homebrew: <code className="install-code">{HOMEBREW_INSTALL}</code>
        </li>
      </ol>
    </div>
  );
}
