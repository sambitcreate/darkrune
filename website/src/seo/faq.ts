import appFacts from "../data/app-facts.json";

export interface FaqItem {
  question: string;
  answer: string;
}

export const FAQ_ITEMS: FaqItem[] = [
  {
    question: "Is Darkrune free and open source?",
    answer:
      "Yes. Darkrune is free to download and open source under the MIT license, with no subscription, no account, and no paid tiers.",
  },
  {
    question: "Which Macs and cameras are supported?",
    answer: `Darkrune runs natively on Apple Silicon Macs with macOS ${appFacts.minMacOS}. It opens RAW files from Sony, Canon, Nikon, Fujifilm, Leica, and DNG, plus standard JPEG, PNG, TIFF, and WebP artwork.`,
  },
  {
    question: "Does Darkrune overwrite my original photos or require a catalog?",
    answer:
      "Never. Open any folder on your Mac and start editing right away. Your edits save non-destructively alongside your files without touching your originals.",
  },
  {
    question: "What can I export for print, web, or Photoshop?",
    answer:
      "Export 16-bit PSD and TIFF files for design and print workflows, or crisp JPEG, PNG, and WebP files for web, with embedded sRGB, Display P3, or Adobe RGB profiles.",
  },
  {
    question: "Can AI agents edit photos inside Darkrune?",
    answer: `Yes. Darkrune ships with a built-in localhost MCP server (${appFacts.mcpTools.length} tools) and the dr command-line tool (${appFacts.cliCommandCount} commands). Changes update live on your canvas with normal undo.`,
  },
];
