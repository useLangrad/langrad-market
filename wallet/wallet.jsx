// The window of Privy for choosing a wallet. It only connects: who somebody is
// is still proved to the market itself, by a signature (crates/market/src/pass.rs).
// `npm ci && npm run build` writes crates/server/page/wallet.js.
import { useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { PrivyProvider, useConnectWallet, usePrivy } from "@privy-io/react-auth";

// Public: it names the app at Privy and opens nothing.
const APP = "cmy9l5v7s01l50gl4qbt2bhzb";
// Only wallets that this browser really has, never a list to install from
const INSTALLED = ["detected_ethereum_wallets"];

let waiting, open, opened;
const ready = new Promise((ok) => { opened = ok; });
const end = (how, what) => { const w = waiting; waiting = undefined; w?.[how](what); };

function Window() {
  const { ready: loaded } = usePrivy();
  const { connectWallet } = useConnectWallet({
    onSuccess: async ({ wallet }) => {
      try { end("ok", { address: wallet.address, provider: await wallet.getEthereumProvider() }); } catch (e) { end("no", e); }
    },
    onError: (code) => end("no", Object.assign(new Error("No wallet was connected."), { privy: String(code) })),
  });
  useEffect(() => {
    open = () => connectWallet({ walletList: INSTALLED, walletChainType: "ethereum-only", description: "Only wallets installed in this browser are shown." });
    if (loaded) opened();
  });
  return null;
}

const SETTINGS = {
  loginMethods: ["wallet"],
  appearance: { theme: "dark", accentColor: "#ffffff", logo: "/icon.svg", walletList: INSTALLED, walletChainType: "ethereum-only", showWalletLoginFirst: true },
  embeddedWallets: { ethereum: { createOnLogin: "off" } },
  externalWallets: { walletConnect: { enabled: false } },
};

/// While somebody chooses, the list is drawn again and again: extensions
/// announce themselves when they are ready, some a moment later (build.mjs).
function App() {
  const [, again] = useState(0);
  useEffect(() => { const t = setInterval(() => waiting && again((n) => n + 1), 300); return () => clearInterval(t); }, []);
  return <PrivyProvider appId={APP} config={{ ...SETTINGS }}><Window /></PrivyProvider>;
}
createRoot(document.body.appendChild(document.createElement("div"))).render(<App />);

/// Resolves to the address and the provider of the wallet that was chosen.
window.chooseWallet = async () => {
  await Promise.race([ready, new Promise((_, no) => setTimeout(() => no(new Error("The wallet window could not be loaded. Check your connection or an ad blocker, then try again.")), 20000))]);
  end("no", new Error("No wallet was connected."));
  return new Promise((ok, no) => { waiting = { ok, no }; open(); });
};
