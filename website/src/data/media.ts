import mediaManifest from "./media-manifest.json";

export const MEDIA_BASE_URL = mediaManifest.baseUrl;

export const DARKROOM_MEDIA = {
  default: mediaManifest.darkroom["darkroom-default"],
  light: mediaManifest.darkroom["darkroom-light"],
  color: mediaManifest.darkroom["darkroom-color"],
  filmstrip: mediaManifest.darkroom["darkroom-filmstrip"],
  settingsDark: mediaManifest.darkroom["darkroom-settings-dark"],
  settingsLight: mediaManifest.darkroom["darkroom-settings-light"],
} as const;

export const OG_MEDIA = mediaManifest.og;
