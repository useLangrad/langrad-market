//! Every amount moves from one account to another. Nothing is ever changed or
//! erased, and only `outside`, the world beyond Langrad, can go below zero.
//! So nothing can be spent twice, whatever the order of events.

use crate::{Refused, refuse};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const OUTSIDE: &str = "outside";
/// Millionths of a dollar
pub const USD: &str = "usd";
/// Billionths of a token
pub const TOKEN: &str = "token";
/// Far above any real amount, and far below where sums could overflow
const MOST: i64 = 1 << 60;

pub const TABLES: &str = "
    CREATE TABLE journal (
        id INTEGER PRIMARY KEY, key TEXT NOT NULL UNIQUE, digest TEXT NOT NULL,
        kind TEXT NOT NULL, at INTEGER NOT NULL, reverses INTEGER UNIQUE REFERENCES journal
    ) STRICT;
    CREATE TABLE postings (
        journal INTEGER NOT NULL REFERENCES journal, account TEXT NOT NULL,
        asset TEXT NOT NULL, amount INTEGER NOT NULL CHECK (amount <> 0),
        PRIMARY KEY (journal, account, asset)
    ) STRICT;
    CREATE INDEX by_account ON postings (account, asset);
    CREATE TABLE balances (
        account TEXT NOT NULL, asset TEXT NOT NULL, amount INTEGER NOT NULL,
        PRIMARY KEY (account, asset), CHECK (amount >= 0 OR account = 'outside')
    ) STRICT;
    CREATE TRIGGER j1 BEFORE UPDATE ON journal BEGIN SELECT RAISE(ABORT, 'the journal never changes'); END;
    CREATE TRIGGER j2 BEFORE DELETE ON journal BEGIN SELECT RAISE(ABORT, 'the journal never changes'); END;
    CREATE TRIGGER p1 BEFORE UPDATE ON postings BEGIN SELECT RAISE(ABORT, 'the journal never changes'); END;
    CREATE TRIGGER p2 BEFORE DELETE ON postings BEGIN SELECT RAISE(ABORT, 'the journal never changes'); END;";

/// `amount` of `asset` from one account to another
pub struct Move<'a> {
    pub from: &'a str,
    pub to: &'a str,
    pub asset: &'a str,
    pub amount: i64,
}

pub fn usd<'a>(from: &'a str, to: &'a str, amount: i64) -> Move<'a> {
    Move {
        from,
        to,
        asset: USD,
        amount,
    }
}

pub fn balance(db: &Connection, account: &str, asset: &str) -> Result<i64> {
    Ok(db
        .query_row(
            "SELECT amount FROM balances WHERE account = ? AND asset = ?",
            [account, asset],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

/// Write one event. The same key with the same content is the same event and
/// moves nothing again; with other content it is refused.
pub fn post(db: &Connection, key: &str, kind: &str, now: i64, moves: &[Move]) -> Result<i64> {
    let mut sums: BTreeMap<(&str, &str), i64> = BTreeMap::new();
    for m in moves {
        ensure!((0..=MOST).contains(&m.amount), "an amount is out of range");
        *sums.entry((m.from, m.asset)).or_default() -= m.amount;
        *sums.entry((m.to, m.asset)).or_default() += m.amount;
    }
    sums.retain(|_, a| *a != 0);
    write(db, key, kind, now, None, &sums)
}

/// Undo one event with a new one. `instead` names accounts that no longer
/// exist and where their share goes now.
pub fn reverse(
    db: &Connection,
    id: i64,
    key: &str,
    now: i64,
    instead: &[(&str, &str)],
) -> Result<i64> {
    let mut q = db.prepare("SELECT account, asset, amount FROM postings WHERE journal = ?")?;
    let legs = q
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<Vec<(String, String, i64)>>>()?;
    ensure!(!legs.is_empty(), refuse("missing", "no such event"));
    let mut sums: BTreeMap<(&str, &str), i64> = BTreeMap::new();
    for (account, asset, amount) in &legs {
        let place = instead.iter().find(|x| x.0 == account);
        *sums
            .entry((place.map_or(account, |x| x.1), asset))
            .or_default() -= amount;
    }
    sums.retain(|_, a| *a != 0);
    write(db, key, "reversal", now, Some(id), &sums)
}

fn write(
    db: &Connection,
    key: &str,
    kind: &str,
    now: i64,
    reverses: Option<i64>,
    sums: &BTreeMap<(&str, &str), i64>,
) -> Result<i64> {
    let content = format!("{kind}{reverses:?}{sums:?}");
    let digest: String = Sha256::digest(content)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let known: Option<(i64, String)> = db
        .query_row("SELECT id, digest FROM journal WHERE key = ?", [key], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    if let Some((id, old)) = known {
        ensure!(
            old == digest,
            refuse("conflict", "this was already recorded with other content")
        );
        return Ok(id);
    }
    db.execute(
        "INSERT INTO journal (key, digest, kind, at, reverses) VALUES (?, ?, ?, ?, ?)",
        params![key, digest, kind, now, reverses],
    )?;
    let id = db.last_insert_rowid();
    for ((account, asset), amount) in sums {
        let after = balance(db, account, asset)? + amount;
        ensure!(
            after >= 0 || *account == OUTSIDE,
            Refused {
                code: "limit",
                text: format!("not enough in {}", account.split(':').next().unwrap_or("")),
            }
        );
        ensure!(after.abs() <= MOST, "a balance is out of range");
        db.execute(
            "INSERT INTO postings VALUES (?, ?, ?, ?)",
            params![id, account, asset, amount],
        )?;
        db.execute(
            "INSERT INTO balances VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET amount = ?3",
            params![account, asset, after],
        )?;
    }
    Ok(id)
}

/// Add everything up again from the first event
pub fn audit(db: &Connection) -> Result<()> {
    let wrong: i64 = db.query_row(
        "SELECT (SELECT count(*) FROM (SELECT 1 FROM postings GROUP BY journal, asset
                                       HAVING sum(amount) <> 0))
              + (SELECT count(*) FROM (SELECT account, asset, sum(amount) s FROM postings
                                       GROUP BY account, asset) p
                 LEFT JOIN balances b USING (account, asset) WHERE b.amount IS NOT p.s)
              + (SELECT count(*) FROM balances b WHERE amount <> 0 AND NOT EXISTS
                 (SELECT 1 FROM postings p WHERE p.account = b.account AND p.asset = b.asset))",
        [],
        |r| r.get(0),
    )?;
    ensure!(wrong == 0, "{wrong} accounts do not add up");
    Ok(())
}
