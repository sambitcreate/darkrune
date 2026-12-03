import cobaltOchre from "../assets/generated/icons/cobalt-ochre.webp";
import carmineSulfur from "../assets/generated/icons/carmine-sulfur.webp";
import viridianPersimmon from "../assets/generated/icons/viridian-persimmon.webp";
import aubergineCitron from "../assets/generated/icons/aubergine-citron.webp";
import prussianApricot from "../assets/generated/icons/prussian-apricot.webp";
import siennaCerulean from "../assets/generated/icons/sienna-cerulean.webp";
import charcoalAmber from "../assets/generated/icons/charcoal-amber.webp";

export interface StudioIcon {
  id: string;
  name: string;
  src: string;
}

export const STUDIO_ICONS: StudioIcon[] = [
  { id: "cobalt-ochre", name: "Cobalt & Ochre", src: cobaltOchre },
  { id: "carmine-sulfur", name: "Carmine & Sulfur", src: carmineSulfur },
  { id: "viridian-persimmon", name: "Viridian & Persimmon", src: viridianPersimmon },
  { id: "aubergine-citron", name: "Aubergine & Citron", src: aubergineCitron },
  { id: "prussian-apricot", name: "Prussian & Apricot", src: prussianApricot },
  { id: "sienna-cerulean", name: "Sienna & Cerulean", src: siennaCerulean },
  { id: "charcoal-amber", name: "Charcoal & Amber", src: charcoalAmber },
];
