import mediaManifest from "./media-manifest.json";

export interface StudioIcon {
  id: string;
  name: string;
  src: string;
}

export const STUDIO_ICONS: StudioIcon[] = [
  {
    id: "cobalt-ochre",
    name: "Cobalt & Ochre",
    src: mediaManifest.icons["cobalt-ochre"].url,
  },
  {
    id: "carmine-sulfur",
    name: "Carmine & Sulfur",
    src: mediaManifest.icons["carmine-sulfur"].url,
  },
  {
    id: "viridian-persimmon",
    name: "Viridian & Persimmon",
    src: mediaManifest.icons["viridian-persimmon"].url,
  },
  {
    id: "aubergine-citron",
    name: "Aubergine & Citron",
    src: mediaManifest.icons["aubergine-citron"].url,
  },
  {
    id: "prussian-apricot",
    name: "Prussian & Apricot",
    src: mediaManifest.icons["prussian-apricot"].url,
  },
  {
    id: "sienna-cerulean",
    name: "Sienna & Cerulean",
    src: mediaManifest.icons["sienna-cerulean"].url,
  },
  {
    id: "charcoal-amber",
    name: "Charcoal & Amber",
    src: mediaManifest.icons["charcoal-amber"].url,
  },
];
