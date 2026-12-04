import appFacts from "../data/app-facts.json";
import { HOMEBREW_INSTALL } from "./site.config";

export interface FaqItem {
  question: string;
  answer: string;
}

const looks = appFacts.builtinLooksCount;
const tools = appFacts.mcpTools.length;
const commands = appFacts.cliCommandCount;
const minMacOS = appFacts.minMacOS;

export const FAQ_ITEMS: FaqItem[] = [
  {
    question: "Is Darkrune free?",
    answer:
      "Yes. Darkrune is free and open source under the MIT License. There is no subscription, no account, and no paid tier.",
  },
  {
    question: "Which Macs and macOS versions does Darkrune support?",
    answer: `Darkrune runs on Apple Silicon Macs with macOS ${minMacOS}. Intel Macs and Windows or Linux installers are not available yet.`,
  },
  {
    question: "Which photo formats can I edit?",
    answer:
      "Darkrune opens RAW, Apple ProRAW, HEIC, JPEG, PNG, TIFF, and WebP. Edits are non-destructive: original files are never overwritten.",
  },
  {
    question: "Does Darkrune modify my originals or upload my photos?",
    answer:
      "No. Originals stay on your Mac. Recipes are saved beside each image as .darkrune-edit.json sidecars, with optional XMP. There is no account and no telemetry. The only optional network use is Sparkle update checks (disable with DARKRUNE_DISABLE_UPDATER=1) and user-initiated SAM model downloads.",
  },
  {
    question: "How do I install and update Darkrune?",
    answer: `Download the signed macOS DMG from this site, or install with Homebrew: ${HOMEBREW_INSTALL}. Sparkle checks for updates daily; approve an update when prompted, or use Darkrune > Check for Updates…. Disable checks with DARKRUNE_DISABLE_UPDATER=1.`,
  },
  {
    question: "Can AI agents control Darkrune?",
    answer: `Yes. Darkrune ships a localhost-only MCP server (${tools} tools) and the dr CLI (${commands} commands). Claude, Cursor, and other MCP clients can grade, mask, apply Analog Looks, and export, with live canvas updates and undo.`,
  },
  {
    question: "How is Darkrune different from Lightroom or Capture One?",
    answer: `Darkrune is a free, GPU-accelerated RAW editor for Apple Silicon: folder-based (no mandatory catalog), ${looks} Analog Looks, on-device AI masks, and agent automation. Capture One and Lightroom remain ahead on tethering, HDR/Pano merge, and some AI tools. See the comparison page for a side-by-side matrix.`,
  },
];
