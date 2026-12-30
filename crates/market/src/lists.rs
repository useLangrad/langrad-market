//! What people see of the books: offers, their own work, their licences, and
//! what waits for a reviewer. Only reading.

use crate::{Market, catalog::needs_role, package, package::Tests, refuse};
use anyhow::Result;
use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Serialize, PartialEq)]
pub struct Offer {
    pub id: i64,
    pub kind: String,
    /// In millionths of a dollar
    pub price: i64,
    /// `None` is for ever
    pub days: Option<i64>,
    pub seats: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Work {
    pub version: i64,
    /// `creator/name@v3`
    pub id: String,
    pub digest: String,
    pub about: String,
    pub terms: String,
    pub state: String,
    /// What the reviewer said
    pub note: String,
    /// Name, licence and size of the base model
    pub base: Value,
    pub tests: Option<Tests>,
    pub checked: Option<Tests>,
    /// Its entry in the public Registry, if the creator made one
    pub onchain: Option<crate::record::Record>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Licence {
    pub id: i64,
    pub worker: String,
    pub version: i64,
    pub kind: String,
    pub price: i64,
    pub until: Option<i64>,
    pub renew: bool,
    /// Names the payment in a dispute; empty when it was free
    pub source: String,
    /// Of the version: a blocked one cannot be used any more
    pub state: String,
    pub digest: String,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Payout {
    pub id: i64,
    pub state: String,
    pub usd: i64,
    pub tokens: i64,
    pub people: i64,
    pub tx: Option<String>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Dispute {
    pub source: String,
    pub amount: i64,
}

fn work(r: &Row) -> rusqlite::Result<Work> {
    Ok(Work {
        version: r.get(0)?,
        id: r.get(1)?,
        digest: r.get(2)?,
        about: r.get(3)?,
        terms: r.get(4)?,
        state: r.get(5)?,
        note: r.get(6)?,
        base: package::short(&r.get::<_, String>(7)?),
        tests: package::tests(&r.get::<_, String>(8)?),
        checked: package::tests(&r.get::<_, String>(9)?),
        onchain: crate::record::read(&r.get::<_, String>(10)?),
    })
}
const WORK: &str = "SELECT id, listing || '@v' || n, digest, about, terms, state, note, base, tests, checked, onchain FROM versions";

impl Market {
    /// The account of a wallet that has signed in before
    pub fn account_of(&self, wallet: &str) -> Result<i64> {
        let wallet = chain::value::address(wallet)?;
        self.0
            .query_row("SELECT id FROM accounts WHERE wallet = ?", [wallet], |r| {
                r.get(0)
            })
            .optional()?
            .ok_or_else(|| refuse("missing", "this wallet has not signed in yet").into())
    }

    pub fn roles(&self, account: i64) -> Result<Vec<String>> {
        let mut q = self
            .0
            .prepare("SELECT role FROM roles WHERE account = ? ORDER BY role")?;
        let rows = q.query_map([account], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn creator_name(&self, account: i64) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT name FROM creators WHERE account = ?",
                [account],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn offers(&self, version: i64) -> Result<Vec<Offer>> {
        let mut q = self.0.prepare(
            "SELECT id, kind, price, days, seats FROM offers
             WHERE version = ? AND open = 1 ORDER BY price, id LIMIT 50",
        )?;
        let rows = q.query_map([version], |r| {
            Ok(Offer {
                id: r.get(0)?,
                kind: r.get(1)?,
                price: r.get(2)?,
                days: r.get(3)?,
                seats: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn my_work(&self, account: i64) -> Result<Vec<Work>> {
        let mut q = self.0.prepare(&format!(
            "{WORK} WHERE creator = ? ORDER BY id DESC LIMIT 200"
        ))?;
        let rows = q.query_map([account], work)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What waits for a review, the oldest first
    pub fn queue(&self, by: i64) -> Result<Vec<Work>> {
        needs_role(&self.0, by, "reviewer")?;
        let mut q = self.0.prepare(&format!(
            "{WORK} WHERE state = 'review' AND creator <> ? ORDER BY id LIMIT 100"
        ))?;
        let rows = q.query_map([by], work)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The file of a version, for its creator and for reviewers
    pub fn file_to_look_at(&self, by: i64, version: i64) -> Result<String> {
        let (creator, digest) = self.file_of(version)?;
        if creator != by {
            needs_role(&self.0, by, "reviewer")?;
        }
        Ok(digest)
    }

    /// Creator and digest of a version
    pub fn file_of(&self, version: i64) -> Result<(i64, String)> {
        self.0
            .query_row(
                "SELECT creator, digest FROM versions WHERE id = ?",
                [version],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| refuse("missing", "no such version").into())
    }

    /// The manifest of the model a version was trained on. While it waits, only
    /// its creator and reviewers get it.
    /// The models that workers on the market were trained on, each with one
    /// version that names it. Somebody who hands in a file on the website
    /// chooses among them.
    pub fn bases(&self) -> Result<Vec<Value>> {
        let mut q = self.0.prepare(
            "SELECT min(id), base FROM versions WHERE state = 'active' GROUP BY base ORDER BY 1",
        )?;
        let all = q.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for one in all {
            let (version, base) = one?;
            let mut v = crate::package::short(&base);
            if v.is_object() {
                v["version"] = version.into();
                out.push(v);
            }
        }
        Ok(out)
    }

    pub fn base_of(&self, by: Option<i64>, version: i64) -> Result<Value> {
        let (creator, state, base): (i64, String, String) = self
            .0
            .query_row(
                "SELECT creator, state, base FROM versions WHERE id = ?",
                [version],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| refuse("missing", "no such version"))?;
        if state != "active" && state != "withdrawn" && by != Some(creator) {
            let by = by.ok_or_else(|| refuse("sign-in", "sign in with your wallet first"))?;
            needs_role(&self.0, by, "reviewer")?;
        }
        Ok(serde_json::from_str(&base)?)
    }

    /// May this person hand in this file? Only for their own waiting version.
    pub fn awaits_file(&self, account: i64, digest: &str) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS (SELECT 1 FROM versions WHERE creator = ? AND digest = ? AND state = 'review')",
            params![account, digest],
            |r| r.get(0),
        )?)
    }

    pub fn licences(&self, account: i64) -> Result<Vec<Licence>> {
        let mut q = self.0.prepare(
            "SELECT l.id, v.listing || '@v' || v.n, v.id, l.kind, l.price, l.until, l.renew, l.source, v.state, v.digest
             FROM licences l JOIN versions v ON v.id = l.version
             WHERE l.account = ? ORDER BY l.id DESC LIMIT 200",
        )?;
        let rows = q.query_map([account], |r| {
            let price = r.get(4)?;
            Ok(Licence {
                id: r.get(0)?,
                worker: r.get(1)?,
                version: r.get(2)?,
                kind: r.get(3)?,
                price,
                until: r.get(5)?,
                renew: r.get(6)?,
                source: if price == 0 { String::new() } else { r.get(7)? },
                state: r.get(8)?,
                digest: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn payouts(&self, by: i64) -> Result<Vec<Payout>> {
        needs_role(&self.0, by, "payer")?;
        let mut q = self.0.prepare(
            "SELECT b.id, b.state, sum(l.usd), sum(l.tokens), count(*), b.tx
             FROM batches b JOIN lines l ON l.batch = b.id GROUP BY b.id ORDER BY b.id DESC LIMIT 50",
        )?;
        let rows = q.query_map([], |r| {
            Ok(Payout {
                id: r.get(0)?,
                state: r.get(1)?,
                usd: r.get(2)?,
                tokens: r.get(3)?,
                people: r.get(4)?,
                tx: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn disputes(&self, by: i64) -> Result<Vec<Dispute>> {
        needs_role(&self.0, by, "arbiter")?;
        let mut q = self.0.prepare(
            "SELECT c.source, coalesce((SELECT sum(amount) FROM postings p
                 WHERE p.journal = c.journal AND p.amount > 0), 0)
             FROM charges c WHERE c.state = 'disputed' ORDER BY c.journal LIMIT 100",
        )?;
        let rows = q.query_map([], |r| {
            Ok(Dispute {
                source: r.get(0)?,
                amount: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
