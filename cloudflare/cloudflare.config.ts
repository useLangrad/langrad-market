// The market at market.langrad.com. Send it from this folder with:
//   ./build.sh && npm ci && cf deploy
import { bindings, defineConfig, defineContainer, exports } from "cf/config";
import * as entrypoint from "./src/index.js" with { type: "cf-worker" };

const server = defineContainer({
  name: "langrad-market",
  schedulingPolicy: "durable-object",
  images: { base: { dockerfile: "./Dockerfile" } },
});

export default defineConfig({
  worker: {
    name: "langrad-market",
    compatibilityDate: "2026-12-01",
    entrypoint,
    domains: ["market.langrad.com"],
    workersDev: false,
    previewUrls: false,
    observability: { logs: { enabled: true } },
    env: {
      MARKET: bindings.durableObject({ worker: "langrad-market", exportName: "Market" }),
      KEPT: bindings.durableObject({ worker: "langrad-market", exportName: "Kept" }),
      // Wallets that may review, with commas between. They sign in once first.
      REVIEWERS: bindings.text("0x70F582Bc89638D818C5a2EbE73f48d4DCbA48462"),
      // The Registry on Robinhood Chain (4663), where creators can enter their versions.
      // The program asks the chain service about it, so it needs the internet.
      REGISTRY: bindings.text("0x8d024a3762E057c63Fc848E55dD188cd7a3C74D7"),
      // Postgres of the owner. Set it once: cf workers secrets update DATABASE_URL
      DATABASE_URL: bindings.secret(),
    },
    exports: {
      Market: exports.durableObject({ storage: "sqlite", container: server }),
      Kept: exports.durableObject({ storage: "sqlite" }),
    },
  },
  containers: [server],
});
