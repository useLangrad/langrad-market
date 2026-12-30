// The books in Postgres, in the schema `market`:
//   books    whole copies, the last 20; the newest one is what the market starts from
//   others   the same as tables to read. They are written anew from the books, so
//            what somebody changes in them by hand does not change the market.
const COPIES = 20;
const TYPES = { INTEGER: "bigint", TEXT: "text" };

const safe = (name) => {
  if (!/^[a-z_]{1,40}$/.test(name) || name === "books") throw new Error("not a name for a table: " + name);
  return `"${name}"`;
};

const hex = (bytes) => Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
const bytes = (text) => Uint8Array.from({ length: text.length / 2 }, (_, i) => parseInt(text.slice(2 * i, 2 * i + 2), 16));

/// The newest books, or nothing if none were ever kept
export async function lastBooks(sql, onlyVersion = false) {
  const [there] = await sql`SELECT to_regclass('market.books') IS NOT NULL AS yes`;
  if (!there.yes) return;
  const [r] = onlyVersion
    ? await sql`SELECT version FROM market.books ORDER BY version DESC LIMIT 1`
    : await sql`SELECT version, encode(data, 'hex') AS data FROM market.books ORDER BY version DESC LIMIT 1`;
  return r && { version: Number(r.version), data: r.data && bytes(r.data) };
}

/// All of it or nothing. False if somebody else kept this version already.
export async function keepBooks(sql, version, data, tables) {
  const all = [
    sql`CREATE SCHEMA IF NOT EXISTS market`,
    sql`CREATE TABLE IF NOT EXISTS market.books (version bigint PRIMARY KEY, at timestamptz NOT NULL DEFAULT now(), data bytea NOT NULL)`,
    sql`INSERT INTO market.books (version, data) VALUES (${version}, decode(${hex(data)}, 'hex'))`,
    sql`DELETE FROM market.books WHERE version <= ${version - COPIES}`,
  ];
  for (const [name, { columns, rows }] of Object.entries(tables)) {
    const table = "market." + safe(name), list = columns.map(([c, type]) => `${safe(c)} ${TYPES[type] ?? "text"}`);
    all.push(sql.query(`CREATE TABLE IF NOT EXISTS ${table} (${list.join(", ")})`));
    for (const c of list) all.push(sql.query(`ALTER TABLE ${table} ADD COLUMN IF NOT EXISTS ${c}`));
    all.push(sql.query(`DELETE FROM ${table}`));
    if (rows.length) {
      const items = rows.map((r) => Object.fromEntries(columns.map(([c], i) => [c, r[i]])));
      const names = columns.map(([c]) => safe(c)).join(", ");
      all.push(sql.query(`INSERT INTO ${table} (${names}) SELECT ${names} FROM json_populate_recordset(NULL::${table}, $1::json)`, [JSON.stringify(items)]));
    }
  }
  try {
    await sql.transaction(all);
    return true;
  } catch (e) {
    if (e.code === "23505") return false;
    throw e;
  }
}
