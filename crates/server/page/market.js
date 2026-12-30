"use strict";
// Texts of strangers only ever become text, never HTML.
const $ = (id) => document.getElementById(id);
let quiet;
const say = (text) => {
  clearTimeout(quiet);
  $("say").textContent = text; $("say").hidden = !text;
  // Above an open dialog, which would cover it
  (document.querySelector("dialog[open]") ?? document.body).append($("say"));
  if (text) quiet = setTimeout(() => { $("say").hidden = true; }, Math.max(8000, text.length * 110));
};
const put = (parent, tag, text, does) => {
  const e = document.createElement(tag);
  if (text !== undefined) e.textContent = text;
  if (does) e.onclick = () => run(e, does);
  parent.append(e);
  return e;
};
const box = (parent, tag, className, text) => { const e = put(parent, tag, text); e.className = className; return e; };
const pill = (parent, text, does, ghost) => { const b = put(parent, "button", text, does); b.type = "button"; b.className = ghost ? "pill ghost" : "pill"; return b; };

/// Asks in a window of the page. `extra` is a box to tick, if there is one.
const sure = (text, yes, more = "", extra) => new Promise((done) => {
  const d = $("sure"), at = $("sure-more");
  $("sure-text").textContent = text; $("sure-yes").textContent = yes; $("sure-no").textContent = "Cancel";
  at.replaceChildren();
  if (more) box(at, "p", "soft", more);
  let tick;
  if (extra) { const l = box(at, "label", "check"); tick = put(l, "input"); tick.type = "checkbox"; l.append(extra); }
  d.returnValue = "no";
  d.onclose = () => done(d.returnValue === "yes" && { extra: !!tick?.checked });
  d.showModal();
  $("sure-no").focus();
});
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

/// What the person chose in the window of Privy: { address, provider }. It is
/// loaded when it is needed the first time (wallet.js, made from the folder wallet).
let chosen, loading;
const wallet = async () => {
  if (chosen) return chosen.address;
  if (!window.chooseWallet) await (loading ??= new Promise((ok, no) => {
    const s = document.createElement("script");
    s.src = "/wallet.js"; s.onload = ok;
    s.onerror = () => { loading = undefined; s.remove(); no(new Error("The wallet window could not be loaded. Try again.")); };
    document.head.append(s);
  }));
  const now = await window.chooseWallet();
  // Another account in the wallet, or none any more: choose again next time.
  now.provider.on?.("accountsChanged", () => { chosen = undefined; });
  chosen = now;
  return chosen.address;
};
const NAMES = { 4663: ["Robinhood Chain", "https://rpc.mainnet.chain.robinhood.com"], 46630: ["Robinhood Chain Testnet", "https://rpc.testnet.chain.robinhood.com"] };
const network = async () => {
  const w = chosen.provider, chainId = "0x" + state.chain.toString(16);
  try { await w.request({ method: "wallet_switchEthereumChain", params: [{ chainId }] }); } catch (e) {
    const known = NAMES[state.chain];
    if (!known || (e.code !== 4902 && e.data?.originalError?.code !== 4902)) throw e;
    await w.request({ method: "wallet_addEthereumChain", params: [{ chainId, chainName: known[0], rpcUrls: [known[1]], nativeCurrency: { name: "Ether", symbol: "ETH", decimals: 18 } }] });
  }
  if (Number(await w.request({ method: "eth_chainId" })) !== state.chain) throw new Error("Your wallet is on another network.");
};
/// Sends one call and waits until it is in a block.
const send = async (from, call) => {
  const { provider } = chosen;
  await network();
  const tx = await provider.request({ method: "eth_sendTransaction", params: [{ from, to: call.to, data: call.data, value: "0x0" }] });
  say(`Sent: ${tx}. Waiting for the chain.`);
  for (let i = 0; i < 90; i++) {
    const r = await provider.request({ method: "eth_getTransactionReceipt", params: [tx] });
    if (r) { if (Number(r.status) !== 1) throw new Error(`The chain refused it: ${tx}`); return tx; }
    await new Promise((ok) => setTimeout(ok, 2000));
  }
  throw new Error(`The chain has not taken it yet: ${tx}. Look again later and do not send it twice.`);
};

/// The entry of a version in the public Registry, for anybody to look at
const proof = (at, r) => {
  const p = box(at, "p", "note proof", "On the chain: "), a = put(p, "a", `${r.tx.slice(0, 10)}…${r.tx.slice(-8)}`);
  a.href = `${state.explorer}/tx/${r.tx}`; a.target = "_blank"; a.rel = "noopener"; a.title = "Transaction " + r.tx;
  a.onclick = (e) => e.stopPropagation();
};
// register(bytes32), addVersion(uint256,bytes32) and the event VersionAdded of contracts/src/Registry.sol
const REGISTER = "0xe1fa8e84", ADD = "0x8f89890d", ADDED = "0x20de034c6b227d18184b56f6453713bc5bc4713671092b9e0508f043b19567ef";
/// The creator enters a version with their own wallet; the market then looks at the chain.
const onChain = (c, x) => {
  if (x.onchain) return proof(c, x.onchain);
  if (!state.registry) return;
  pill(box(c, "div", "acts"), "Put on chain", async () => {
    // What was sent and not yet confirmed here is not sent, and paid for, twice.
    const key = "chain:" + x.version;
    let sent = JSON.parse(localStorage.getItem(key) ?? "null");
    if (!sent) {
      const name = (w) => w.id.split("@")[0], before = me.work.find((w) => w.onchain?.registry === state.registry && name(w) === name(x));
      if (!await sure("Enter this version in the public Registry?", "Enter it", `Your wallet signs one transaction on ${NAMES[state.chain]?.[0] ?? "the chain"}. It costs a little ETH and moves nothing else. Your wallet and the fingerprint of the file stay public for ever.`)) return;
      const from = await wallet();
      if (from.toLowerCase() !== me.wallet) throw new Error("Choose the wallet you signed in with: " + me.wallet);
      const tx = await send(from, { to: state.registry, data: before ? ADD + before.onchain.agent.toString(16).padStart(64, "0") + x.digest : REGISTER + x.digest });
      const r = await chosen.provider.request({ method: "eth_getTransactionReceipt", params: [tx] });
      const log = r.logs.find((l) => l.address.toLowerCase() === state.registry && l.topics[0] === ADDED);
      if (!log) throw new Error("The transaction made no entry: " + tx);
      sent = { version: x.version, agent: Number(BigInt(log.topics[1])), block: Number(BigInt(r.blockNumber)), tx };
      localStorage.setItem(key, JSON.stringify(sent));
    }
    try { await api("onchain", sent); } catch (e) { if (e.why && e.why !== "wait") localStorage.removeItem(key); throw e; }
    localStorage.removeItem(key);
    await load(); await workers();
    say("It is on the chain now. Anybody can look at the transaction.");
  }, true);
};

$("sign").onclick = () => run($("sign"), async () => {
  if (me) { await api("sign-out", {}); chosen = undefined; return load(); }
  const from = await wallet();
  say("Now sign the message in your wallet. It moves no money.");
  const { message } = await api("challenge", { wallet: from });
  const hex = "0x" + [...new TextEncoder().encode(message)].map((b) => b.toString(16).padStart(2, "0")).join("");
  await api("sign-in", { message, signature: await chosen.provider.request({ method: "personal_sign", params: [hex, from] }) });
  await load();
});
$("claim").onclick = () => run($("claim"), async () => { await api("claim", {}); await load(); });
const form = (id, does) => { $(id).onsubmit = (e) => { e.preventDefault(); run(e.submitter ?? $(id), does); }; };

form("search", async () => { await workers(); $("find").scrollIntoView(); });
form("buy", async () => {
  const from = await wallet();
  const { quote, calls } = await api("quote", { usd: millionths($("dollars").value) });
  if (from.toLowerCase() !== quote.wallet) throw new Error("Choose the wallet you signed in with: " + quote.wallet);
  if (!await sure(`Pay ${coins(quote.tokens)} for ${usd(quote.usd)} of credits?`, "Pay", "Your wallet asks twice: for permission and for the payment.")) return;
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
/// The same questions, before and after the training
const bars = (at, x, who) => {
  const b = box(at, "div", "bars");
  b.role = "img"; b.ariaLabel = `${who}: ${x.after} of ${x.total} general questions right, ${x.before} before it was trained.`;
  for (const [name, n, now] of [["Before", x.before], ["Now", x.after, true]]) {
    const c = now ? "now" : "";
    box(b, "span", c, name);
    put(box(b, "i", c), "b").style.setProperty("--w", (100 * n) / x.total + "%");
    box(b, "span", c, `${n}/${x.total}`);
  }
};
/// "mira/lumen-helper@v1" in its parts
const parts = (id) => { const [, by, name, v] = /^(?:(.*)\/)?(.*?)(?:@(.*))?$/.exec(id); return { by, name, v }; };
const cover = (at, id, price, tag, open) => {
  const c = box(at, "div", "cover"), top = box(c, "div", "top"), low = put(c, "div"), p = parts(id);
  c.prepend(living(p.by + "/" + p.name));
  box(top, "span", "chip", tag);
  if (price) box(top, "span", "chip price", price);
  const h = put(low, open ? "h3" : "h2", open ? undefined : p.name);
  if (open) { const b = put(h, "button", p.name); b.type = "button"; b.onclick = open; } else h.id = "more-name";
  box(low, "p", "by", `by ${p.by}${p.v ? " · " + p.v : ""}`);
  return c;
};
const good = (at, i, id, price, tag, open) => {
  const c = box(at, "article", "good");
  c.ariaLabel = id; c.style.setProperty("--i", Math.min(i, 8));
  cover(c, id, price, tag, open);
  return box(c, "div", "body");
};
const empty = (at, which, title, text) => { const e = box(at, "div", "empty"); e.append(living(title, which)); put(e, "h3", title); if (text) put(e, "p", text); };
const price = (w) => {
  const all = (w.offers ?? []).map((o) => o.price);
  if (!all.length) return "";
  const least = Math.min(...all);
  return (all.length > 1 && Math.max(...all) !== least ? "from " : "") + (least ? usd(least) : "Free");
};
/// Everything about one worker, in a window
const more = (w, acts) => {
  const d = $("more"), close = () => d.close();
  d.replaceChildren();
  const x = pill(cover(d, w.id, price(w), w.base ? w.base.name : "worker").querySelector(".top"), "Close", undefined, true);
  x.onclick = close;
  const c = box(d, "div", "body");
  box(c, "p", "about", w.about);
  if (acts) acts(box(c, "div", "offers"));
  const t = put(c, "div"); put(t, "h3", "What the tests said");
  box(t, "p", "note", `The same ${(w.tests ?? w.checked)?.total ?? 100} general questions, with and without what it learned. They show damage, not how good it is at its own task.`);
  for (const [who, v] of [["Its creator measured", w.tests], ["A reviewer measured", w.checked]]) { box(t, "p", "label", v ? who : `${who}: nothing yet`).style.margin = "14px 0 8px"; if (v) bars(t, v, who); }
  if (w.base) { const b = put(c, "div"); put(b, "h3", "Trained on"); box(b, "p", "note", `${w.base.name}, licence ${w.base.license}, ${size(w.base.bytes)}. Langrad downloads it by itself if you do not have it.`); }
  const l = put(c, "div"); put(l, "h3", "What you may do with it"); box(l, "p", "terms", w.terms);
  put(put(l, "p"), "code", "SHA-256 " + w.digest);
  if (w.onchain) proof(l, w.onchain);
  d.onclick = (e) => { if (e.target === d) close(); };
  d.showModal(); d.scrollTop = 0;
};
let code = new URLSearchParams(location.search).get("link");
const linking = async () => {
  $("link").hidden = !code;
  if (!code) return;
  $("allow").hidden = !me;
  $("linkcreator").hidden = !me || !!me.creator;
  $("linkname").textContent = me ? `${(await api("link/look", { code })).name} shows the code ${code}.` : `Sign in with your wallet first. The code is ${code}.`;
};
$("allow").onclick = () => run($("allow"), async () => {
  // The name first: if it is taken, the computer is not connected yet and the person can choose another.
  const name = $("linkcreatorname").value.trim();
  if (name && !me.creator) await api("creator", { name });
  await api("link/allow", { code });
  code = null; // it works once
  history.replaceState(null, "", "/");
  await load();
  $("link").hidden = true;
  say("Connected. Go back to Langrad.");
});

/// A file of a worker, handed in on this page. Its model is one that workers on
/// the market were trained on already, because the page cannot describe a model.
const hex = (raw) => [...new Uint8Array(raw)].map((b) => b.toString(16).padStart(2, "0")).join("");
form("upload", async () => {
  if (!me) throw new Error("Sign in with your wallet first.");
  const file = $("upfile").files[0];
  if (file.size > 256 * 1024 * 1024) throw new Error("This file is larger than 256 MB.");
  if (!me.creator) {
    const name = $("upcreator").value.trim();
    if (!name) throw new Error("Choose your name as a creator first.");
    await api("creator", { name });
  }
  say("Reading the file…");
  const digest = hex(await crypto.subtle.digest("SHA-256", await file.arrayBuffer()));
  // Sent before, and only the file got lost on the way? Then only the file again.
  if (!me.work.some((w) => w.digest === digest && w.state === "review"))
    await api("submit", { name: $("upname").value, digest, about: $("upabout").value, terms: $("upterms").value, base_from: Number($("upbase").value), offer: { kind: "personal", price: 0, days: null, seats: 1 } });
  say("Uploading the file…");
  await api("file/" + digest, file, "PUT");
  $("upname").value = $("upabout").value = $("upfile").value = ""; $("upsure").checked = false;
  await load();
  say("Handed in. A reviewer tests it before others can find it.");
});

const LENGTH = (days) => (days ? `for ${days} days` : "for ever");
const buy = async (w, o) => {
  if (!me) throw new Error("Sign in with your wallet first.");
  const what = `${o.kind} licence, ${LENGTH(o.days)}`;
  const yes = await sure(o.price ? `Buy ${w.id} for ${usd(o.price)} of your credits?` : `Get ${w.id} for free?`, o.price ? "Buy" : "Get it", what,
    o.days !== null && o.price > 0 && `Also pay ${usd(o.price)} again every ${o.days} days, until I stop it`);
  if (!yes) return;
  await api("buy", { offer: o.id, price: o.price, renew: yes.extra, key: crypto.randomUUID() });
  $("more").close();
  await load();
  $("yours").scrollIntoView();
  say("It is yours. In Langrad, open Market and add it to your workers.");
};
const workers = async () => {
  const words = $("words").value.trim(), all = await api("workers?q=" + encodeURIComponent(words)), at = $("workers");
  at.replaceChildren();
  $("count").textContent = all.length ? `${all.length} ${all.length === 1 ? "worker" : "workers"}${words ? ` for “${words}”` : ""}` : "";
  if (!all.length) return words ? empty(at, "walk", "Nothing found.", "Try another word.") : empty(at, "work", "Nothing is offered yet.", "The first worker could be yours: teach one in Langrad and hand it in.");
  all.forEach((w, i) => {
    const open = () => more(w, (at) => { for (const o of w.offers) {
      const r = box(at, "div", "row"), t = put(r, "div");
      put(t, "b", o.price ? usd(o.price) : "Free"); box(t, "p", "note", `${o.kind} licence, ${LENGTH(o.days)}`);
      pill(r, o.price ? "Buy" : "Get it", () => buy(w, o));
    } });
    const c = good(at, i, w.id, price(w), w.base ? w.base.name : "worker", open);
    box(c, "p", "about", w.about);
    const x = w.checked ?? w.tests;
    if (x) bars(c, x, w.checked ? "A reviewer measured" : "Its creator measured");
    if (w.onchain) proof(c, w.onchain);
  });
};

const offerForm = (c, w) => {
  const l = box(c, "div", "line"), kind = put(l, "select"), price = put(l, "input"), days = put(l, "input"), acts = box(c, "div", "acts");
  for (const k of ["personal", "commercial"]) put(kind, "option", k);
  kind.ariaLabel = "Kind of licence";
  price.placeholder = price.ariaLabel = "Dollars, 0 is free"; days.placeholder = days.ariaLabel = "Days, or empty";
  pill(acts, "Offer it", async () => {
    await api("offer", { version: w.version, kind: kind.value, price: millionths(price.value), days: days.value ? Number(days.value) : null, seats: 1 });
    await load();
    await workers();
    say("Offered.");
  });
  pill(acts, "Stop offering it", async () => { if (await sure("Stop offering " + w.id + "?", "Stop offering it", "What was sold stays valid.")) { await api("withdraw", { id: w.version }); await load(); await workers(); } }, true);
};

const load = async () => {
  state = await api("state");
  try { me = await api("me"); } catch (e) { if (e.why !== "sign-in") throw e; me = undefined; }
  $("sign").textContent = me ? "Sign out" : "Connect wallet";
  for (const e of document.querySelectorAll(".mine")) e.hidden = !me;
  $("token").textContent = state.token ? `The token of Langrad is ${state.token} on chain ${state.chain}. Any other address is not ours.` : "The token of Langrad is not there yet. Any token that claims to be it is not ours.";
  $("buy").hidden = !state.credits; $("closed").hidden = state.credits; $("claim").hidden = !state.token || !state.levels.length;
  const role = (r) => !!me?.roles.includes(r);
  $("reviews").hidden = !role("reviewer"); $("disputed").hidden = !role("arbiter"); $("paying").hidden = !role("payer");
  await linking().catch((e) => { $("link").hidden = true; say(e.message); });
  const bases = await api("bases");
  $("upbase").replaceChildren(...bases.map((b) => Object.assign(document.createElement("option"), { value: b.version, textContent: `${b.name} · ${b.license}` })));
  $("upload").hidden = !bases.length; $("upnone").hidden = !!bases.length;
  $("upcreatorbox").hidden = !!me?.creator;
  if (!me) return;
  $("account").textContent = me.creator ?? "";
  $("bought").textContent = usd(me.pass.bought);
  $("pass").textContent = `Included units today: ${me.pass.left} of ${me.pass.units} (${me.pass.level}).`;
  $("creator").hidden = !!me.creator; $("submit").hidden = !me.creator;
  const e = $("earned"); e.replaceChildren();
  for (const [n, what] of [[me.earned.paid, "paid out"], [me.earned.ready, "ready to be paid"], [me.earned.waiting, "waiting"]]) { const p = put(e, "p"); put(p, "b", usd(n)); put(p, "span", what); }

  const l = $("licences"); l.replaceChildren();
  if (!me.licences.length) empty(l, "hand", "Nothing yet.", "What you get from the market is listed here.");
  me.licences.forEach((x, i) => {
    const blocked = x.state === "blocked", ended = x.until && x.until * 1000 < Date.now();
    const c = good(l, i, x.worker, "", `${x.kind} licence`);
    box(c, "p", "note", blocked ? "Blocked, because it is not safe. Do not use it." : ended ? "Ended" : x.until ? "Until " + new Date(x.until * 1000).toLocaleString() : "For ever");
    const acts = box(c, "div", "acts");
    if (!blocked && !ended) { const a = box(acts, "a", "pill ghost", "Download the file"); a.href = "/api/file?licence=" + x.id; }
    if (x.renew) pill(acts, "Do not renew", async () => { await api("stop-renewal", { id: x.id }); await load(); }, true);
    if (x.source) pill(acts, "Dispute the payment", async () => { if (await sure("Ask a person to decide about this payment?", "Ask")) { await api("dispute", { source: x.source }); say("A person will decide."); } }, true);
  });
  const a = $("apps"); a.replaceChildren();
  if (!me.apps.length) box(a, "p", "soft", "None yet. In Langrad, open Market and choose “Connect this computer”.");
  for (const x of me.apps) {
    const c = box(a, "div", "row"), t = put(c, "div");
    put(t, "p", x.name); box(t, "p", "note", "since " + new Date(x.created * 1000).toLocaleDateString());
    pill(c, "Disconnect", async () => { await api("link/remove", { id: x.id }); await load(); }, true);
  }
  const w = $("work"); w.replaceChildren();
  me.work.forEach((x, i) => {
    const c = good(w, i, x.id, "", { review: "In review", active: "On the market", refused: "Refused", rejected: "Refused", withdrawn: "Not offered", blocked: "Blocked" }[x.state] ?? x.state);
    if (x.state === "review") box(c, "p", "note", me.uploaded[i] ? "A reviewer tests it next." : "The file did not arrive: hand it in again from Langrad.");
    if (x.note) box(c, "p", "note", x.note);
    if (x.state === "active") { onChain(c, x); offerForm(c, x); }
  });
  if (role("reviewer")) {
    const at = $("queue"); at.replaceChildren();
    const all = await api("queue");
    if (!all.length) empty(at, "two", "Nothing is waiting.");
    all.forEach((x, i) => {
      const c = good(at, i, x.id, "", x.checked ? "Tested by you" : "Not tested yet", () => more(x));
      box(c, "p", "about", x.about);
      if (x.checked) bars(c, x.checked, "A reviewer measured"); else { box(c, "p", "note", "Test it in Langrad first, on the page Market or with"); put(c, "code", `langrad market check ${x.version}`); }
      const note = put(c, "input"); note.placeholder = note.ariaLabel = "Note for the creator";
      const acts = box(c, "div", "acts");
      for (const ok of [true, false]) pill(acts, ok ? "Allow" : "Refuse", async () => { await api("review", { version: x.version, digest: x.digest, good: ok, note: note.value }); await load(); await workers(); say(ok ? "Allowed. Others can find it now." : "Refused."); }, !ok);
      const a = box(acts, "a", "pill ghost", "File"); a.href = "/api/file?version=" + x.version;
    });
  }
  if (role("arbiter")) {
    const at = $("disputes"); at.replaceChildren();
    for (const x of await api("disputes")) {
      const c = box(at, "div", "row"), acts = (put(c, "h3", `${x.source}: ${usd(x.amount)}`), box(c, "div", "acts"));
      for (const pay_back of [true, false]) pill(acts, pay_back ? "Pay the buyer back" : "The payment stays", async () => { await api("decide", { source: x.source, pay_back }); await load(); }, !pay_back);
    }
  }
  if (role("payer")) {
    const at = $("payouts"); at.replaceChildren();
    for (const x of await api("payouts")) {
      const c = box(at, "div", "row"), t = put(c, "div"), acts = box(c, "div", "acts");
      put(t, "h3", `Payout ${x.id}: ${x.state}`); put(t, "p", `${usd(x.usd)}, ${coins(x.tokens)}, ${x.people} people${x.tx ? "\n" + x.tx : ""}`);
      if (x.state === "proposed") pill(acts, "Approve", async () => { await api("payout/approve", { id: x.id }); await load(); });
      if (["proposed", "approved"].includes(x.state)) pill(acts, "Cancel", async () => { await api("payout/cancel", { id: x.id }); await load(); });
      if (["approved", "submitted"].includes(x.state)) pill(acts, "Show the list and the calls to sign", async () => {
        const { calls, lines } = await api("payout/calls", { id: x.id });
        const list = box(c, "div", "list");
        for (const n of lines) put(list, "p", `${n.wallet}: ${coins(n.tokens)}`);
        const who = { propose: "Sign as the proposer", approve: "Sign as the approver", execute: "Pay it out" };
        for (const call of calls) pill(list, who[call.what], async () => { say("Sent: " + await send(await wallet(), call)); });
      });
    }
  }
};
$("hero").prepend(living("Langrad market", "person"));
load().then(workers).catch((e) => say(e.message));
