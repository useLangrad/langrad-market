// The market runs as one program in one container, whose disk is emptied with
// each start. Its books and files are kept in the object `Kept`; the program
// answers only after that (crates/server/src/keep.rs).
import { DurableObject, WorkerEntrypoint } from "cloudflare:workers";
import { neon } from "@neondatabase/serverless";
import { keepBooks, lastBooks } from "./neon.js";

const PART = 1 << 20; // one row may have 2 MB
// What the program knows. Scanners ask for a thousand other things all day,
// which must not start or keep awake anything.
const KNOWN = /^\/(|(market|glass|wallet)\.js|market\.css|icon\.svg|(hand|walk|work|two|person|wave)\.webp|(text|code)\.woff2|api\/[a-z0-9/-]+)$/;
const IDLE = 2 * 3600 * 1000; // without visitors the program is stopped

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.protocol !== "https:") return Response.redirect("https://" + url.host + url.pathname + url.search, 301);
    if (!KNOWN.test(url.pathname)) return new Response("Not found", { status: 404 });
    const heads = new Headers(request.headers);
    // Only Cloudflare knows who asks; what a visitor writes here is replaced.
    heads.set("X-Visitor", request.headers.get("CF-Connecting-IP") ?? "unknown");
    const answer = await env.MARKET.getByName("market").fetch(new Request(request, { headers: heads }));
    const out = new Response(answer.body, answer);
    out.headers.set("Strict-Transport-Security", "max-age=31536000");
    return out;
  },
};

/// The only way out of the container
export class ToKept extends WorkerEntrypoint {
  async fetch(request) {
    const kept = this.env.KEPT.getByName("market"), name = /^\/files\/([0-9a-f]{64})$/.exec(new URL(request.url).pathname)?.[1];
    if (request.method !== "PUT" || !name) return kept.fetch(request);
    // A file is cut here and handed over part by part, each one waited for.
    // Sent in one piece, 40 MB overload the object that keeps them.
    if (await kept.whole(name)) return new Response();
    let n = 0, rest = new Uint8Array();
    for await (const chunk of request.body) {
      let at = 0;
      if (rest.length) {
        at = Math.min(PART - rest.length, chunk.length);
        const all = new Uint8Array(rest.length + at);
        all.set(rest); all.set(chunk.subarray(0, at), rest.length); rest = all;
        if (rest.length < PART) continue;
        await kept.part(name, n++, rest); rest = new Uint8Array();
      }
      for (; chunk.length - at >= PART; at += PART) await kept.part(name, n++, chunk.slice(at, at + PART));
      rest = chunk.slice(at);
    }
    if (rest.length) await kept.part(name, n++, rest);
    // Counts as there only when the last part has arrived; the program checks the digest.
    await kept.done(name, n);
    return new Response();
  }
}

export class Market extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    if (ctx.container.running) ctx.blockConcurrencyWhile(() => ctx.container.setInactivityTimeout(IDLE));
  }

  /// One start at a time, and again after new code, rules or reviewers
  ready() {
    if (this.starting && this.up && !this.ctx.container.running) this.starting = undefined; // it ended
    return this.starting ??= this.start().catch((e) => { this.starting = undefined; throw e; });
  }

  async start() {
    const c = this.ctx.container, wanted = JSON.stringify([c.images.base, this.env.REVIEWERS, this.env.REGISTRY]), runs = await this.ctx.storage.get("runs");
    console.log("start", c.running, runs === wanted ? "the same" : "something newer");
    if (c.running && runs !== wanted) await c.destroy("a newer version");
    if (!c.running) {
      await c.interceptOutboundHttp("kept.internal", this.ctx.exports.ToKept({}));
      c.start({ image: c.images.base, instance: "lite", enableInternet: true, env: { LANGRAD_MARKET_REVIEWERS: this.env.REVIEWERS, LANGRAD_MARKET_REGISTRY: this.env.REGISTRY } });
      await this.ctx.storage.put("runs", wanted);
      await c.setInactivityTimeout(IDLE);
    }
    // No monitor() here: while it waits, Cloudflare keeps the old code of this
    // object for up to 15 minutes after a deploy.
    this.up = false;
    for (let i = 0; i < 150; i++) {
      try {
        const r = await c.getTcpPort(8080).fetch("http://market/api/state");
        await r.arrayBuffer();
        if (r.ok) { this.up = true; return; }
      } catch { /* not listening yet */ }
      await new Promise((ok) => setTimeout(ok, 200));
    }
    throw new Error("the program did not start");
  }

  async fetch(request) {
    try {
      await this.ready();
      const url = new URL(request.url);
      return await this.ctx.container.getTcpPort(8080).fetch(new Request("http://market" + url.pathname + url.search, request));
    } catch (e) {
      console.error(String(e));
      this.starting = undefined;
      return Response.json({ error: "wait", text: "The market is starting. Try again in a moment." }, { status: 503, headers: { "Retry-After": "5", "Cache-Control": "no-store" } });
    }
  }
}

/// The books are kept in the Postgres database of the owner (neon.js), with the
/// last state also here. The files of workers are only here, by their digest.
/// Cloudflare can bring this back to any moment of the last 30 days.
export class Kept extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec("CREATE TABLE IF NOT EXISTS parts (name TEXT, n INTEGER, data BLOB, PRIMARY KEY (name, n)) WITHOUT ROWID");
    this.sql.exec("CREATE TABLE IF NOT EXISTS wholes (name TEXT PRIMARY KEY, parts INTEGER, version INTEGER)");
  }

  whole(name) { return this.sql.exec("SELECT parts, version FROM wholes WHERE name = ?", name).toArray()[0]; }

  send(name) {
    const w = this.whole(name);
    if (!w) return new Response(null, { status: 404 });
    let n = 0;
    const body = new ReadableStream({
      pull: (to) => {
        if (n === w.parts) return to.close();
        to.enqueue(new Uint8Array(this.sql.exec("SELECT data FROM parts WHERE name = ? AND n = ?", name, n++).one().data));
      },
    });
    return new Response(body, { headers: { "X-Version": String(w.version) } });
  }

  /// An error of the database is not "there is nothing": the market then waits.
  async books() {
    const last = await lastBooks(neon(this.env.DATABASE_URL));
    if (!last) return this.send("books");
    return new Response(last.data, { headers: { "X-Version": String(last.version) } });
  }

  async keep(request, after) {
    const all = await request.arrayBuffer(), length = Number(request.headers.get("X-Books"));
    if (!length || length >= all.byteLength) return new Response(null, { status: 400 });
    const data = all.slice(0, length), tables = JSON.parse(new TextDecoder().decode(all.slice(length)));
    const sql = neon(this.env.DATABASE_URL), last = await lastBooks(sql, true), version = last?.version ?? this.whole("books")?.version ?? 0;
    if (after !== String(version)) return new Response(null, { status: 409 });
    if (!(await keepBooks(sql, version + 1, new Uint8Array(data), tables))) return new Response(null, { status: 409 });
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("DELETE FROM parts WHERE name = 'books'");
      let n = 0;
      for (let at = 0; at < length; at += PART) this.sql.exec("INSERT INTO parts VALUES ('books', ?, ?)", n++, data.slice(at, at + PART));
      this.sql.exec("INSERT OR REPLACE INTO wholes VALUES ('books', ?, ?)", n, version + 1);
    });
    return new Response();
  }

  async fetch(request) {
    const url = new URL(request.url), put = request.method === "PUT", digest = /^\/files\/([0-9a-f]{64})$/.exec(url.pathname)?.[1];
    if (url.pathname === "/files" && !put) return Response.json(this.sql.exec("SELECT name FROM wholes WHERE name <> 'books'").toArray().map((r) => r.name));
    const name = url.pathname === "/books" ? "books" : digest;
    if (!name) return new Response(null, { status: 404 });
    if (name === "books") return put ? this.keep(request, url.searchParams.get("after")) : this.books();
    if (!put) return this.send(name);
    return new Response(null, { status: 404 }); // files come in parts, through ToKept
  }

  part(name, n, data) { this.sql.exec("INSERT OR REPLACE INTO parts VALUES (?, ?, ?)", name, n, data); }
  done(name, parts) { this.sql.exec("INSERT OR REPLACE INTO wholes VALUES (?, ?, 1)", name, parts); }
}
