// Stands in for the object `Kept`, with the real database: node --env-file=FILE test-neon.mjs
import http from "node:http";
import { neon } from "@neondatabase/serverless";
import { keepBooks, lastBooks } from "./src/neon.js";
const sql = neon(process.env.DATABASE_URL);
http.createServer(async (q, r) => {
  const url = new URL(q.url, "http://x"), parts = [];
  for await (const c of q) parts.push(c);
  const all = Buffer.concat(parts);
  try {
    if (url.pathname === "/files") return r.end("[]");
    if (url.pathname !== "/books") return r.writeHead(404).end();
    if (q.method === "GET") { const l = await lastBooks(sql); return l ? r.writeHead(200, { "X-Version": l.version }).end(l.data) : r.writeHead(404).end(); }
    const n = Number(q.headers["x-books"]), v = (await lastBooks(sql, true))?.version ?? 0;
    const ok = url.searchParams.get("after") === String(v) && await keepBooks(sql, v + 1, new Uint8Array(all.subarray(0, n)), JSON.parse(all.subarray(n)));
    r.writeHead(ok ? 200 : 409).end();
  } catch (e) { console.error(String(e)); r.writeHead(500).end(); }
}).listen(8131, "127.0.0.1");
