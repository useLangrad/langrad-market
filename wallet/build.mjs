// One file with only what choosing an installed wallet needs. The kit of Privy
// also brings card payments, Solana, codes to scan and more, each loaded on
// demand; none of it can be reached here, so it is left out.
import { readFileSync } from "node:fs";
import { build } from "esbuild";

const NOT = /^(@stripe\/|@solana|@solana-program\/|@walletconnect\/|@reown\/|@x402\/|@farcaster\/|@base-org\/|@coinbase\/|@simplewebauthn\/|@marsidev\/|permissionless|@abstract-foundation\/|@safe-global\/)/;
// Privy makes the list once, when the window opens, and misses extensions that
// it finds a moment later. With the length it is made again (App in wallet.jsx).
const LIST = ["getWallets(i,r)),[m,i,r])", "getWallets(i,r)),[m,i,i.length,r])"];
let mended = 0;
const r = await build({
  entryPoints: ["wallet.jsx"], outfile: "../crates/server/page/wallet.js", bundle: true, minify: true, metafile: true,
  format: "iife", target: "es2022", jsx: "automatic", legalComments: "none", define: { "process.env.NODE_ENV": '"production"', global: "window" },
  plugins: [{ name: "left out", setup(b) {
    b.onResolve({ filter: NOT }, (a) => ({ path: a.path, namespace: "out" }));
    b.onLoad({ filter: /ConnectWalletView-[^/]*\.mjs$/ }, (a) => {
      const text = readFileSync(a.path, "utf8");
      mended += text.split(LIST[0]).length - 1;
      return { contents: text.replace(...LIST), loader: "js" };
    });
    b.onLoad({ filter: /.*/, namespace: "out" }, () => ({ contents: "module.exports = {};", loader: "js" }));
  } }],
});
if (mended !== 1) throw new Error("Privy changed: look at LIST in build.mjs");
const by = {};
for (const [i, v] of Object.entries(Object.values(r.metafile.outputs)[0].inputs)) { const n = (i.match(/node_modules\/((@[^/]+\/)?[^/]+)/g) ?? ["own"]).pop(); by[n] = (by[n] ?? 0) + v.bytesInOutput; }
console.log(Object.values(r.metafile.outputs)[0].bytes, "bytes;", Object.entries(by).sort((a, b) => b[1] - a[1]).slice(0, 8).map(([n, b]) => n.slice(13) + " " + b).join(", "));
