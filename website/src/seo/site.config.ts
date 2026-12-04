/** Site-wide constants that are not per-route SEO copy. */

export const REPO_URL = "https://github.com/sambitcreate/darkrune";
export const LICENSE_URL = `${REPO_URL}/blob/main/LICENSE`;
export const OG_IMAGE_URL = "https://darkrune.app/og-image.jpg";
export const OG_IMAGE_ALT = "Darkrune darkroom workspace on a Mac, grading a RAW photo";
export const HOMEBREW_CASK = "sambitcreate/tap/darkrune";
export const HOMEBREW_INSTALL = `brew install --cask ${HOMEBREW_CASK}`;
export const APPCAST_URL = "https://sambitcreate.github.io/darkrune/appcast.xml";

/**
 * Cloudflare Web Analytics beacon token.
 * Leave empty to omit the script. Sambit supplies the token after creating
 * a Web Analytics site in the Cloudflare dashboard.
 */
export const cloudflareAnalyticsToken = "";
