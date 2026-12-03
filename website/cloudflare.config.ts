import { defineConfig } from "cf/config";

export default defineConfig({
  worker: {
    name: "darkrune-website",
    compatibilityDate: "2026-12-03",
    workersDev: false,
    previewUrls: false,
    domains: ["darkrune.app", "www.darkrune.app"],
    assets: {
      htmlHandling: "drop-trailing-slash",
      notFoundHandling: "single-page-application",
    },
    observability: {
      enabled: true,
      logs: { enabled: true, invocationLogs: true, headSamplingRate: 1 },
      traces: { enabled: true, headSamplingRate: 1 },
    },
  },
});
