//! What creators offer: versions that never change, a review by somebody
//! else, and licences to use or download one version.

use crate::{
    Market, ledger, ledger::usd, package, package::Tests, pass::DAY, plain_name, policy, refuse,
    usage::charge,
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::Value;

pub const TABLES: &str = "
    CREATE TABLE roles (account INTEGER NOT NULL REFERENCES accounts,
        role TEXT NOT NULL CHECK (role IN ('reviewer', 'arbiter', 'payer')), PRIMARY KEY (account, role)) STRICT;
    CREATE TABLE creators (account INTEGER PRIMARY KEY REFERENCES accounts, name TEXT NOT NULL UNIQUE) STRICT;
    CREATE TABLE versions (
        id INTEGER PRIMARY KEY, listing TEXT NOT NULL, creator INTEGER NOT NULL REFERENCES creators,
        n INTEGER NOT NULL, digest TEXT NOT NULL, about TEXT NOT NULL, terms TEXT NOT NULL,
        read_ INTEGER NOT NULL, write_ INTEGER NOT NULL, sponsored INTEGER NOT NULL,
        state TEXT NOT NULL CHECK (state IN ('review', 'active', 'refused', 'withdrawn', 'blocked')),
        reviewer INTEGER REFERENCES accounts, note TEXT NOT NULL DEFAULT '', at INTEGER NOT NULL,
        UNIQUE (listing, n)
    ) STRICT;
    CREATE TABLE offers (
        id INTEGER PRIMARY KEY, version INTEGER NOT NULL REFERENCES versions,
        kind TEXT NOT NULL CHECK (kind IN ('personal', 'commercial', 'api')),
        price INTEGER NOT NULL CHECK (price >= 0), days INTEGER, seats INTEGER NOT NULL,
        open INTEGER NOT NULL DEFAULT 1
    ) STRICT;
    CREATE TABLE licences (
        id INTEGER PRIMARY KEY, key TEXT NOT NULL UNIQUE, account INTEGER NOT NULL REFERENCES accounts,
        offer INTEGER NOT NULL REFERENCES offers, version INTEGER NOT NULL REFERENCES versions,
        kind TEXT NOT NULL, price INTEGER NOT NULL, days INTEGER, seats INTEGER NOT NULL,
        until INTEGER, renew INTEGER NOT NULL, paid INTEGER NOT NULL DEFAULT 1,
        source TEXT NOT NULL
    ) STRICT;
    CREATE TABLE seats (licence INTEGER NOT NULL REFERENCES licences, who TEXT NOT NULL,
        PRIMARY KEY (licence, who)) STRICT;";

/// Added after the first tables: the base model, what the creator measured,
/// and what a reviewer measured.
pub const MORE: &str = "
    ALTER TABLE versions ADD COLUMN base TEXT NOT NULL DEFAULT '';
    ALTER TABLE versions ADD COLUMN tests TEXT NOT NULL DEFAULT '';
    ALTER TABLE versions ADD COLUMN checked TEXT NOT NULL DEFAULT '';";

/// What a creator hands in. The files stay elsewhere; only their digest is here.
#[derive(Debug, Clone)]
pub struct Package {
    pub name: String,
    pub digest: String,
    pub about: String,
    pub terms: String,
    /// The manifest of the model it was trained on
    pub base: Value,
    /// What the creator measured. A file handed in on the website comes
    /// without it; then only the reviewer's result is shown.
    pub tests: Option<Tests>,
    /// Service units for 1000 tokens read, and for 1000 written
    pub read: i64,
    pub write: i64,
    /// May the fund pay for calls?
    pub sponsored: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Personal,
    Commercial,
    /// Use through Langrad only; the files cannot be downloaded
    Api,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Commercial => "commercial",
            Self::Api => "api",
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Listed {
    /// `creator/name@v3`
    pub id: String,
    pub version: i64,
    pub about: String,
    pub terms: String,
    pub read: i64,
    pub write: i64,
    pub sponsored: bool,
    pub digest: String,
    /// Name, licence and size of the base model
    pub base: Value,
    /// Measured by the creator, and by a reviewer
    pub tests: Option<Tests>,
    pub checked: Option<Tests>,
    /// Its entry in the public Registry, if the creator made one
    pub onchain: Option<crate::record::Record>,
}

pub(crate) struct Version {
    pub id: i64,
    pub creator: i64,
    pub state: String,
    pub sponsored: bool,
}

pub(crate) fn version(db: &Connection, id: i64) -> Result<Version> {
    db.query_row(
        "SELECT id, creator, state, sponsored FROM versions WHERE id = ?",
        [id],
        |r| {
            Ok(Version {
                id: r.get(0)?,
                creator: r.get(1)?,
                state: r.get(2)?,
                sponsored: r.get(3)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| refuse("missing", "no such version").into())
}

pub(crate) fn needs_role(db: &Connection, account: i64, role: &str) -> Result<()> {
    let has: bool = db.query_row(
        "SELECT EXISTS (SELECT 1 FROM roles WHERE account = ? AND role = ?)",
        params![account, role],
        |r| r.get(0),
    )?;
    ensure!(has, refuse("denied", "this account may not do that"));
    Ok(())
}

impl Market {
    /// Only for the operator's own tools
    pub fn give_role(&mut self, account: i64, role: &str) -> Result<()> {
        self.change(|tx| {
            tx.execute(
                "INSERT OR IGNORE INTO roles VALUES (?, ?)",
                params![account, role],
            )?;
            Ok(())
        })
    }

    pub fn become_creator(&mut self, account: i64, name: &str) -> Result<()> {
        plain_name(name)?;
        ensure!(name != "langrad", refuse("conflict", "this name is taken"));
        self.change(|tx| {
            let done = tx.execute(
                "INSERT INTO creators VALUES (?, ?) ON CONFLICT DO NOTHING",
                params![account, name],
            )?;
            let same: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM creators WHERE account = ? AND name = ?)",
                params![account, name],
                |r| r.get(0),
            )?;
            ensure!(
                done == 1 || same,
                refuse(
                    "conflict",
                    "this name is taken, or you already have another"
                )
            );
            Ok(())
        })
    }

    /// Hand in the next version. Nobody can use it before a review.
    pub fn submit(&mut self, account: i64, p: &Package, now: i64) -> Result<i64> {
        plain_name(&p.name)?;
        let hex = p.digest.len() == 64 && p.digest.bytes().all(|b| b.is_ascii_hexdigit());
        ensure!(hex, refuse("invalid", "the digest must be a SHA-256"));
        ensure!(
            !p.terms.trim().is_empty() && !p.about.trim().is_empty(),
            refuse("invalid", "say what it does and under which terms")
        );
        ensure!(
            p.about.len() <= 4000 && p.terms.len() <= 20_000,
            refuse("invalid", "the text is too long")
        );
        ensure!(
            [p.read, p.write]
                .iter()
                .all(|x| (0..=1_000_000_000).contains(x)),
            refuse("invalid", "a price is out of range")
        );
        let base = package::base(&p.base)?;
        let tests = p.tests.as_ref().map(Tests::text).transpose()?;
        let tests = tests.unwrap_or_default();
        self.change(|tx| {
            let creator: String = tx
                .query_row(
                    "SELECT name FROM creators WHERE account = ?",
                    [account],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(|| refuse("denied", "choose a creator name first"))?;
            let listing = format!("{creator}/{}", p.name);
            tx.execute(
                "INSERT INTO versions (listing, creator, n, digest, about, terms, read_, write_,
                                       sponsored, state, at, base, tests)
                 SELECT ?1, ?2, coalesce(max(n), 0) + 1, ?3, ?4, ?5, ?6, ?7, ?8, 'review', ?9, ?10, ?11
                 FROM versions WHERE listing = ?1",
                params![
                    listing,
                    account,
                    p.digest.to_lowercase(),
                    p.about,
                    p.terms,
                    p.read,
                    p.write,
                    p.sponsored,
                    now,
                    base,
                    tests
                ],
            )?;
            Ok(tx.last_insert_rowid())
        })
    }

    /// What a reviewer measured with the file itself. Without it a version
    /// cannot be allowed.
    pub fn checked(&mut self, by: i64, id: i64, digest: &str, tests: &Tests) -> Result<()> {
        let text = tests.text()?;
        self.change(|tx| {
            needs_role(tx, by, "reviewer")?;
            ensure!(
                version(tx, id)?.creator != by,
                refuse("denied", "nobody tests their own work")
            );
            let done = tx.execute(
                "UPDATE versions SET checked = ? WHERE id = ? AND state = 'review' AND digest = ?",
                params![text, id, digest],
            )?;
            ensure!(
                done == 1,
                refuse(
                    "conflict",
                    "this is not waiting for review, or it is another package"
                )
            );
            Ok(())
        })
    }

    /// The reviewer states which files were looked at, so that nothing else
    /// can be approved by mistake.
    pub fn review(&mut self, by: i64, id: i64, digest: &str, good: bool, note: &str) -> Result<()> {
        self.change(|tx| {
            needs_role(tx, by, "reviewer")?;
            let v = version(tx, id)?;
            ensure!(
                v.creator != by,
                refuse("denied", "nobody reviews their own work")
            );
            let tested: bool = tx.query_row(
                "SELECT checked <> '' FROM versions WHERE id = ?",
                [id],
                |r| r.get(0),
            )?;
            ensure!(
                !good || tested,
                refuse("conflict", "a reviewer must test it in Langrad first")
            );
            let done = tx.execute(
                "UPDATE versions SET state = ?, reviewer = ?, note = ?
                 WHERE id = ? AND state = 'review' AND digest = ?",
                params![
                    if good { "active" } else { "refused" },
                    by,
                    note,
                    id,
                    digest
                ],
            )?;
            ensure!(
                done == 1,
                refuse(
                    "conflict",
                    "this is not waiting for review, or it is another package"
                )
            );
            Ok(())
        })
    }

    /// The creator stops offering a version. Licences already sold stay valid.
    pub fn withdraw(&mut self, account: i64, id: i64) -> Result<()> {
        self.change(|tx| {
            let v = version(tx, id)?;
            ensure!(v.creator == account, refuse("missing", "no such version"));
            let done = tx.execute(
                "UPDATE versions SET state = 'withdrawn' WHERE id = ? AND state IN ('active', 'review')",
                [id],
            )?;
            ensure!(done == 1, refuse("conflict", "this version is not offered"));
            Ok(())
        })
    }

    /// Stop every new use of a dangerous version at once
    pub fn block(&mut self, by: i64, id: i64, why: &str) -> Result<()> {
        self.change(|tx| {
            needs_role(tx, by, "reviewer")?;
            version(tx, id)?;
            tx.execute(
                "UPDATE versions SET state = 'blocked', note = ? WHERE id = ?",
                params![why, id],
            )?;
            Ok(())
        })
    }

    pub fn search(&self, words: &str) -> Result<Vec<Listed>> {
        let like = format!(
            "%{}%",
            words
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let mut q = self.0.prepare(
            "SELECT listing || '@v' || n, id, about, terms, read_, write_, sponsored, digest,
                    base, tests, checked, onchain
             FROM versions WHERE state = 'active' AND (listing LIKE ?1 ESCAPE '\\' OR about LIKE ?1 ESCAPE '\\')
             ORDER BY listing, n DESC LIMIT 200",
        )?;
        let rows = q.query_map([like], |r| {
            Ok(Listed {
                id: r.get(0)?,
                version: r.get(1)?,
                about: r.get(2)?,
                terms: r.get(3)?,
                read: r.get(4)?,
                write: r.get(5)?,
                sponsored: r.get(6)?,
                digest: r.get(7)?,
                base: package::short(&r.get::<_, String>(8)?),
                tests: package::tests(&r.get::<_, String>(9)?),
                checked: package::tests(&r.get::<_, String>(10)?),
                onchain: crate::record::read(&r.get::<_, String>(11)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// `days` of `None` is for ever. An offer can be made while the version
    /// waits for its review; nobody can buy it before that is done.
    pub fn offer(
        &mut self,
        account: i64,
        id: i64,
        kind: Kind,
        price: i64,
        days: Option<i64>,
        seats: i64,
    ) -> Result<i64> {
        ensure!(
            (0..=1_000_000_000_000).contains(&price)
                && days.is_none_or(|d| (1..=3660).contains(&d))
                && (1..=100_000).contains(&seats),
            refuse("invalid", "the price, days or seats are out of range")
        );
        self.change(|tx| {
            let v = version(tx, id)?;
            ensure!(v.creator == account, refuse("missing", "no such version"));
            ensure!(
                v.state == "active" || v.state == "review",
                refuse("conflict", "this version is not offered")
            );
            tx.execute(
                "INSERT INTO offers (version, kind, price, days, seats) VALUES (?, ?, ?, ?, ?)",
                params![id, kind.word(), price, days, seats],
            )?;
            Ok(tx.last_insert_rowid())
        })
    }

    /// Buy with bought credits. `price` is what the buyer saw. `renew` is the
    /// buyer's yes to pay the same again each time.
    pub fn buy(
        &mut self,
        account: i64,
        offer: i64,
        price: i64,
        renew: bool,
        key: &str,
        now: i64,
    ) -> Result<i64> {
        self.change(|tx| {
            let old: Option<(i64, i64)> = tx
                .query_row(
                    "SELECT id, offer FROM licences WHERE key = ?",
                    [format!("{account}:{key}")],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((id, same)) = old {
                ensure!(same == offer, refuse("conflict", "this key was used for another order"));
                return Ok(id);
            }
            let (v, asked, days): (i64, i64, Option<i64>) = tx
                .query_row(
                    "SELECT version, price, days FROM offers WHERE id = ? AND open = 1",
                    [offer],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?
                .ok_or_else(|| refuse("missing", "no such offer"))?;
            ensure!(asked == price, refuse("conflict", "the price is different now"));
            let v = version(tx, v)?;
            ensure!(v.state == "active", refuse("denied", "this version is not offered any more"));
            ensure!(v.creator != account, refuse("denied", "this is your own work"));
            tx.execute(
                "INSERT INTO licences (key, account, offer, version, kind, price, days, seats, until, renew, source)
                 SELECT ?1, ?2, id, version, kind, price, days, seats, ?3, ?4, '' FROM offers WHERE id = ?5",
                params![format!("{account}:{key}"), account, days.map(|d| now + d * DAY),
                        renew && days.is_some(), offer],
            )?;
            let id = tx.last_insert_rowid();
            pay_licence(tx, id, 1, now)?;
            Ok(id)
        })
    }

    pub fn stop_renewal(&mut self, account: i64, licence: i64) -> Result<()> {
        self.change(|tx| {
            let done = tx.execute(
                "UPDATE licences SET renew = 0 WHERE id = ? AND account = ?",
                [licence, account],
            )?;
            ensure!(done == 1, refuse("missing", "no such licence"));
            Ok(())
        })
    }

    /// Renew what is due and wanted. Too little credit ends it quietly;
    /// nothing else is ever charged.
    pub fn renew(&mut self, now: i64) -> Result<usize> {
        self.change(|tx| {
            let due = tx
                .prepare(
                    "SELECT l.id, l.paid, l.account, l.price FROM licences l JOIN versions v ON v.id = l.version
                     WHERE l.renew = 1 AND l.until <= ? AND v.state = 'active'",
                )?
                .query_map([now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<Vec<(i64, i64, i64, i64)>>>()?;
            let mut done = 0;
            for (id, paid, account, price) in due {
                if ledger::balance(tx, &format!("bought:{account}"), ledger::USD)? < price {
                    tx.execute("UPDATE licences SET renew = 0 WHERE id = ?", [id])?;
                    continue;
                }
                tx.execute(
                    "UPDATE licences SET paid = paid + 1, until = ? + days * 86400 WHERE id = ?",
                    [now, id],
                )?;
                pay_licence(tx, id, paid + 1, now)?;
                done += 1;
            }
            Ok(done)
        })
    }

    /// May this person use, or download, this version with this licence now?
    /// The first use takes a seat.
    pub fn may_use(
        &mut self,
        licence: i64,
        account: i64,
        who: &str,
        download: bool,
        now: i64,
    ) -> Result<i64> {
        self.change(|tx| {
            let (v, kind, seats, until, source): (i64, String, i64, Option<i64>, String) = tx
                .query_row(
                    "SELECT version, kind, seats, until, source FROM licences WHERE id = ? AND account = ?",
                    [licence, account],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?
                .ok_or_else(|| refuse("missing", "no such licence"))?;
            ensure!(until.is_none_or(|u| now < u), refuse("ended", "this licence has ended"));
            let taken_back: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM charges WHERE source = ? AND state = 'reversed')",
                [source],
                |r| r.get(0),
            )?;
            ensure!(!taken_back, refuse("ended", "this licence was paid back"));
            let v = version(tx, v)?;
            ensure!(
                v.state != "blocked",
                refuse("denied", "this version was blocked because it is not safe")
            );
            ensure!(
                !download || kind != "api",
                refuse("denied", "this licence does not allow downloads")
            );
            tx.execute("INSERT OR IGNORE INTO seats VALUES (?, ?)", params![licence, who])?;
            let taken: i64 =
                tx.query_row("SELECT count(*) FROM seats WHERE licence = ?", [licence], |r| r.get(0))?;
            ensure!(taken <= seats, refuse("limit", "all seats of this licence are taken"));
            Ok(v.id)
        })
    }
}

fn pay_licence(db: &Connection, id: i64, time: i64, now: i64) -> Result<()> {
    let (account, price, creator): (i64, i64, i64) = db.query_row(
        "SELECT l.account, l.price, v.creator FROM licences l JOIN versions v ON v.id = l.version WHERE l.id = ?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let source = format!("licence:{id}:{time}");
    db.execute(
        "UPDATE licences SET source = ? WHERE id = ?",
        params![source, id],
    )?;
    if price == 0 {
        return Ok(());
    }
    let p = policy(db)?.1;
    let (from, held) = (format!("bought:{account}"), format!("held:{source}"));
    ledger::post(
        db,
        &format!("hold:{source}"),
        "licence",
        now,
        &[usd(&from, &held, price)],
    )?;
    charge(
        db, &p, &source, price, &p.sale, creator, None, account, &from, now,
    )
}
