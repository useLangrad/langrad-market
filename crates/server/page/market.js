"use strict";
// Texts of strangers only ever become text, never HTML.
const $ = (id) => document.getElementById(id);
const say = (text) => { $("say").textContent = text; $("say").hidden = !text; };
const put = (parent, tag, text, does) => {
  const e = document.createElement(tag);
  if (text !== undefined) e.textContent = text;
  if (does) e.onclick = () => run(e, does);
  parent.append(e);
  return e;
};
const usd = (n) => "$" + (n / 1e6).toFixed(n % 10000 ? 6 : 2).replace(/(\.\d\d\d*?)0+$/, "$1");
// Billionths of a token as text, without losing any place
const coins = (n) => { const b = BigInt(n), rest = String(b % 1000000000n).padStart(9, "0").replace(/0+$/, ""); return `${b / 1000000000n}${rest ? "." + rest : ""} GRAD`; };
const millionths = (text) => {
  const m = /^(\d{1,6})(?:\.(\d{1,2}))?$/.exec(text.trim());
  if (!m) throw new Error("Write an amount like 10 or 2.50.");
  return Number(m[1]) * 1e6 + Number((m[2] ?? "").padEnd(6, "0"));
};
let state, me;

const run = async (button, does) => {
  button.disabled = true;
  say("");
  try { await does(); } catch (e) { say(e.code === 4001 ? "You said no in your wallet. Nothing was sent." : e.message || String(e)); }
  button.disabled = false;
};
const api = async (path, body, method = body === undefined ? "GET" : "POST") => {
  const file = body instanceof Blob;
  const r = await fetch("/api/" + path, { method, body: body === undefined ? undefined : file ? body : JSON.stringify(body) });
  const v = await r.json();
  if (!r.ok) throw Object.assign(new Error(v.text), { why: v.error });
  return v;
};

const wallet = async () => {
  if (!window.ethereum) throw new Error("There is no wallet in this browser. Open this page in the browser where your wallet is.");
  const [from] = await window.ethereum.request({ method: "eth_requestAccounts" });
  return from;
};
const NAMES = { 4663: ["Robinhood Chain", "https://rpc.mainnet.chain.robinhood.com"], 46630: ["Robinhood Chain Testnet", "https://rpc.testnet.chain.robinhood.com"] };
const network = async () => {
  const w = window.ethereum, chainId = "0x" + state.chain.toString(16);
  try { await w.request({ method: "wallet_switchEthereumChain", params: [{ chainId }] }); } catch (e) {
    const known = NAMES[state.chain];
    if (!known || (e.code !== 4902 && e.data?.originalError?.code !== 4902)) throw e;
    await w.request({ method: "wallet_addEthereumChain", params: [{ chainId, chainName: known[0], rpcUrls: [known[1]], nativeCurrency: { name: "Ether", symbol: "ETH", decimals: 18 } }] });
  }
  if (Number(await w.request({ method: "eth_chainId" })) !== state.chain) throw new Error("Your wallet is on another network.");
};
/// Sends one call and waits until it is in a block.
const send = async (from, call) => {
  await network();
  const tx = await window.ethereum.request({ method: "eth_sendTransaction", params: [{ from, to: call.to, data: call.data, value: "0x0" }] });
  say(`Sent: ${tx}. Waiting for the chain.`);
  for (let i = 0; i < 90; i++) {
    const r = await window.ethereum.request({ method: "eth_getTransactionReceipt", params: [tx] });
    if (r) { if (Number(r.status) !== 1) throw new Error(`The chain refused it: ${tx}`); return tx; }
    await new Promise((ok) => setTimeout(ok, 2000));
  }
  throw new Error(`The chain has not taken it yet: ${tx}. Look again later and do not send it twice.`);
};

$("sign").onclick = () => run($("sign"), async () => {
  if (me) { await api("sign-out", {}); return load(); }
  const from = await wallet();
  const { message } = await api("challenge", { wallet: from });
  const hex = "0x" + [...new TextEncoder().encode(message)].map((b) => b.toString(16).padStart(2, "0")).join("");
  await api("sign-in", { message, signature: await window.ethereum.request({ method: "personal_sign", params: [hex, from] }) });
  await load();
});
$("claim").onclick = () => run($("claim"), async () => { await api("claim", {}); await load(); });
const form = (id, does) => { $(id).onsubmit = (e) => { e.preventDefault(); run(e.submitter ?? $(id), does); }; };

form("search", () => workers());
form("buy", async () => {
  const from = await wallet();
  const { quote, calls } = await api("quote", { usd: millionths($("dollars").value) });
  if (from.toLowerCase() !== quote.wallet) throw new Error("Choose the wallet you signed in with: " + quote.wallet);
  if (!confirm(`Pay ${coins(quote.tokens)} for ${usd(quote.usd)} of credits? Your wallet asks twice: for permission and for the payment.`)) return;
  for (const call of calls) {
    if (Date.now() / 1000 > quote.until - 60) throw new Error("This price has ended. Nothing more was sent; start again.");
    await send(from, call);
  }
  say("Paid. The credits appear when the chain says that the payment is final. That can take some minutes.");
});
form("creator", async () => {
  const name = $("name").value.trim();
  await api("creator", { name });
  await load();
});
$("propose").onclick = () => run($("propose"), async () => {
  const { payout } = await api("payout/propose", {});
  await load();
  if (payout === null) say("Nothing is ready to be paid.");
});

const size = (n) => (n >= 1e9 ? (n / 1e9).toFixed(1) + " GB" : Math.ceil(n / 1e6) + " MB");
const right = (x) => `${x.after} of ${x.total} general questions right, ${x.before} before it was trained`;
/// Where it comes from and what the tests said
const facts = (c, w) => {
  if (w.base) put(c, "p", `Trained on ${w.base.name} (${w.base.license}, ${size(w.base.bytes)})`);
  if (w.tests) put(c, "p", `Its creator measured: ${right(w.tests)}.`);
  put(c, "p", w.checked ? `A reviewer measured: ${right(w.checked)}.` : "No reviewer has tested it yet.");
};
const code = new URLSearchParams(location.search).get("link");
const linking = async () => {
  $("link").hidden = !code;
  if (!code) return;
  $("allow").hidden = !me;
  $("linkname").textContent = me ? `${(await api("link/look", { code })).name} shows the code ${code}.` : `Sign in with your wallet first. The code is ${code}.`;
};
$("allow").onclick = () => run($("allow"), async () => {
  await api("link/allow", { code });
  history.replaceState(null, "", "/");
  await load();
  $("link").hidden = true;
  say("Connected. Go back to Langrad.");
});

const LENGTH = (days) => (days ? `for ${days} days` : "for ever");
const workers = async () => {
  const all = await api("workers?q=" + encodeURIComponent($("words").value)), at = $("workers");
  at.replaceChildren();
  if (!all.length) put(at, "p", "Nothing is offered yet.");
  for (const w of all) {
    const c = put(at, "div");
    c.className = "card";
    put(c, "h3", w.id); put(c, "p", w.about); facts(c, w);
    const t = put(c, "details"); put(t, "summary", "Terms and file"); put(t, "p", w.terms); put(t, "p", "SHA-256 " + w.digest);
    for (const o of w.offers) put(c, "button", `${o.kind}, ${LENGTH(o.days)}: ${o.price ? usd(o.price) : "free"}`, async () => {
      if (!me) throw new Error("Sign in with your wallet first.");
      if (!confirm(`Buy ${w.id} (${o.kind}, ${LENGTH(o.days)}) for ${usd(o.price)} of your credits?`)) return;
      const renew = o.days !== null && o.price > 0 && confirm(`Also pay ${usd(o.price)} again every ${o.days} days, until you stop it? Cancel means only once.`);
      await api("buy", { offer: o.id, price: o.price, renew, key: crypto.randomUUID() });
      await load();
      say("It is yours. You find it under Bought.");
    });
  }
};

const offerForm = (c, w) => {
  const kind = put(c, "select"), price = put(c, "input"), days = put(c, "input");
  for (const k of ["personal", "commercial"]) put(kind, "option", k);
  kind.ariaLabel = "Kind of licence";
  price.placeholder = price.ariaLabel = "Price in dollars, 0 is free"; days.placeholder = days.ariaLabel = "Days, empty is for ever";
  put(c, "button", "Offer it", async () => {
    await api("offer", { version: w.version, kind: kind.value, price: millionths(price.value), days: days.value ? Number(days.value) : null, seats: 1 });
    await load();
    await workers();
    say("Offered.");
  });
  put(c, "button", "Stop offering it", async () => { if (confirm("Stop offering " + w.id + "? What was sold stays valid.")) { await api("withdraw", { id: w.version }); await load(); await workers(); } });
};

const load = async () => {
  state = await api("state");
  try { me = await api("me"); } catch (e) { if (e.why !== "sign-in") throw e; me = undefined; }
  $("sign").textContent = me ? "Sign out" : "Sign in with a wallet";
  for (const e of document.querySelectorAll(".mine")) e.hidden = !me;
  $("token").textContent = state.token ? `The token of Langrad is ${state.token} on chain ${state.chain}. Any other address is not ours.` : "The token of Langrad is not there yet. Any token that claims to be it is not ours.";
  $("buy").hidden = !state.credits; $("closed").hidden = state.credits; $("claim").hidden = !state.token || !state.levels.length;
  const role = (r) => !!me?.roles.includes(r);
  $("reviews").hidden = !role("reviewer"); $("disputed").hidden = !role("arbiter"); $("paying").hidden = !role("payer");
  await linking().catch((e) => { $("link").hidden = true; say(e.message); });
  if (!me) return;
  $("account").textContent = me.creator ?? "";
  $("pass").textContent = `Credits: ${usd(me.pass.bought)}. Included units today: ${me.pass.left} of ${me.pass.units} (${me.pass.level}).`;
  $("creator").hidden = !!me.creator; $("submit").hidden = !me.creator;
  $("earned").textContent = `Earned: ${usd(me.earned.waiting)} waiting, ${usd(me.earned.ready)} ready, ${usd(me.earned.paid)} paid out.`;

  const l = $("licences"); l.replaceChildren();
  if (!me.licences.length) put(l, "p", "Nothing yet.");
  for (const x of me.licences) {
    const c = put(l, "div"); c.className = "card";
    put(c, "h3", x.worker); put(c, "p", `${x.kind}, ${x.until ? "until " + new Date(x.until * 1000).toLocaleString() : "for ever"}${x.state === "blocked" ? ". Blocked because it is not safe" : ""}`);
    const a = put(c, "a", "Download"); a.href = "/api/file?licence=" + x.id;
    if (x.renew) put(c, "button", "Do not renew", async () => { await api("stop-renewal", { id: x.id }); await load(); });
    if (x.source) put(c, "button", "Dispute the payment", async () => { if (confirm("Ask a person to decide about this payment?")) { await api("dispute", { source: x.source }); say("A person will decide."); } });
  }
  const a = $("apps"); a.replaceChildren();
  if (!me.apps.length) put(a, "p", "None yet. In Langrad, open Market and choose Connect.");
  for (const x of me.apps) {
    const c = put(a, "div"); c.className = "card";
    put(c, "h3", x.name); put(c, "p", "since " + new Date(x.created * 1000).toLocaleDateString());
    put(c, "button", "Disconnect", async () => { await api("link/remove", { id: x.id }); await load(); });
  }
  const w = $("work"); w.replaceChildren();
  me.work.forEach((x, i) => {
    const c = put(w, "div"); c.className = "card";
    put(c, "h3", x.id); put(c, "p", { review: me.uploaded[i] ? "Waiting for review" : "The file did not arrive: hand it in again from Langrad", active: "Offered", refused: "Refused", withdrawn: "Not offered any more", blocked: "Blocked" }[x.state] + (x.note ? `: ${x.note}` : ""));
    if (x.state === "active") offerForm(c, x);
  });
  if (role("reviewer")) {
    const at = $("queue"); at.replaceChildren();
    for (const x of await api("queue")) {
      const c = put(at, "div"); c.className = "card";
      put(c, "h3", x.id); put(c, "p", x.about); facts(c, x); put(c, "p", x.terms);
      if (!x.checked) put(c, "p", `Test it first: langrad market check ${x.version}`); put(c, "p", "SHA-256 " + x.digest);
      const a = put(c, "a", "Download the file"); a.href = "/api/file?version=" + x.version;
      const note = put(c, "input"); note.placeholder = note.ariaLabel = "Note for the creator";
      for (const good of [true, false]) put(c, "button", good ? "Allow" : "Refuse", async () => { await api("review", { version: x.version, digest: x.digest, good, note: note.value }); await load(); await workers(); });
    }
  }
  if (role("arbiter")) {
    const at = $("disputes"); at.replaceChildren();
    for (const x of await api("disputes")) {
      const c = put(at, "div"); c.className = "card";
      put(c, "h3", `${x.source}: ${usd(x.amount)}`);
      for (const pay_back of [true, false]) put(c, "button", pay_back ? "Pay the buyer back" : "The payment stays", async () => { await api("decide", { source: x.source, pay_back }); await load(); });
    }
  }
  if (role("payer")) {
    const at = $("payouts"); at.replaceChildren();
    for (const x of await api("payouts")) {
      const c = put(at, "div"); c.className = "card";
      put(c, "h3", `Payout ${x.id}: ${x.state}`); put(c, "p", `${usd(x.usd)}, ${coins(x.tokens)}, ${x.people} people${x.tx ? "\n" + x.tx : ""}`);
      if (x.state === "proposed") put(c, "button", "Approve", async () => { await api("payout/approve", { id: x.id }); await load(); });
      if (["proposed", "approved"].includes(x.state)) put(c, "button", "Cancel", async () => { await api("payout/cancel", { id: x.id }); await load(); });
      if (["approved", "submitted"].includes(x.state)) put(c, "button", "Show the list and the calls to sign", async () => {
        const { calls, lines } = await api("payout/calls", { id: x.id });
        const box = put(c, "div");
        for (const n of lines) put(box, "p", `${n.wallet}: ${coins(n.tokens)}`);
        const who = { propose: "Sign as the proposer", approve: "Sign as the approver", execute: "Pay it out" };
        for (const call of calls) put(box, "button", who[call.what], async () => { say("Sent: " + await send(await wallet(), call)); });
      });
    }
  }
};
load().then(workers).catch((e) => say(e.message));
