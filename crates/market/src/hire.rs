//! One worker hires another for one job. The money is set aside first and
//! leaves once. A worker can only spend inside a budget that its owner set.

use crate::{Market, catalog, ledger, ledger::usd, policy, refuse, usage::charge};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

pub const TABLES: &str = "
    CREATE TABLE budgets (
        id INTEGER PRIMARY KEY, account INTEGER NOT NULL REFERENCES accounts, worker TEXT NOT NULL,
        per_job INTEGER NOT NULL, most INTEGER NOT NULL, spent INTEGER NOT NULL DEFAULT 0,
        seller INTEGER REFERENCES accounts, until INTEGER NOT NULL, open INTEGER NOT NULL DEFAULT 1,
        CHECK (spent BETWEEN 0 AND most)
    ) STRICT;
    CREATE TABLE hires (
        id INTEGER PRIMARY KEY, buyer INTEGER NOT NULL REFERENCES accounts,
        version INTEGER NOT NULL REFERENCES versions, seller INTEGER NOT NULL REFERENCES accounts,
        task TEXT NOT NULL, price INTEGER, valid INTEGER, seconds INTEGER, budget INTEGER REFERENCES budgets,
        until INTEGER, result TEXT,
        state TEXT NOT NULL CHECK (state IN ('asked', 'quoted', 'open', 'delivered', 'disputed', 'released', 'refunded'))
    ) STRICT;";

#[derive(Debug, Serialize, Clone)]
pub struct Hire {
    pub id: i64,
    pub buyer: i64,
    pub seller: i64,
    /// SHA-256 of exactly what is sent to the seller
    pub task: String,
    pub price: Option<i64>,
    pub valid: Option<i64>,
    pub seconds: Option<i64>,
    pub budget: Option<i64>,
    pub until: Option<i64>,
    pub result: Option<String>,
    pub state: String,
}

fn get(db: &Connection, id: i64) -> Result<Hire> {
    db.query_row(
        "SELECT id, buyer, seller, task, price, valid, seconds, budget, until, result, state
         FROM hires WHERE id = ?",
        [id],
        |r| {
            Ok(Hire {
                id: r.get(0)?,
                buyer: r.get(1)?,
                seller: r.get(2)?,
                task: r.get(3)?,
                price: r.get(4)?,
                valid: r.get(5)?,
                seconds: r.get(6)?,
                budget: r.get(7)?,
                until: r.get(8)?,
                result: r.get(9)?,
                state: r.get(10)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| refuse("missing", "no such job").into())
}

fn step(db: &Connection, id: i64, from: &str, to: &str) -> Result<()> {
    let done = db.execute(
        "UPDATE hires SET state = ? WHERE id = ? AND state = ?",
        params![to, id, from],
    )?;
    ensure!(done == 1, refuse("conflict", "the job is not at this step"));
    Ok(())
}

fn digest(text: &str) -> Result<()> {
    ensure!(
        text.len() == 64
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        refuse("invalid", "a SHA-256 in small letters is needed")
    );
    Ok(())
}

/// `to_seller` is divided like any sale; the rest goes back to the buyer.
fn finish(db: &Connection, h: &Hire, to_seller: i64, now: i64) -> Result<()> {
    let p = policy(db)?.1;
    let price = h.price.unwrap_or(0);
    let source = format!("hire:{}", h.id);
    let (held, bought) = (format!("held:{source}"), format!("bought:{}", h.buyer));
    if to_seller > 0 {
        charge(
            db, &p, &source, to_seller, &p.sale, h.seller, None, h.buyer, &bought, now,
        )?;
        // The buyer already had time to look at the work.
        db.execute(
            "UPDATE charges SET state = 'upheld' WHERE source = ?",
            [&source],
        )?;
    }
    ledger::post(
        db,
        &format!("rest:{source}"),
        "job ended",
        now,
        &[usd(&held, &bought, price - to_seller)],
    )?;
    if let Some(b) = h.budget {
        db.execute(
            "UPDATE budgets SET spent = spent - ? WHERE id = ?",
            [price - to_seller, b],
        )?;
    }
    Ok(())
}

impl Market {
    /// Let a worker spend by itself, within limits
    #[allow(clippy::too_many_arguments)]
    pub fn budget(
        &mut self,
        account: i64,
        worker: &str,
        per_job: i64,
        most: i64,
        seller: Option<i64>,
        until: i64,
    ) -> Result<i64> {
        ensure!(
            0 < per_job && per_job <= most && !worker.is_empty(),
            refuse("invalid", "the limits of this budget make no sense")
        );
        self.change(|tx| {
            tx.execute(
                "INSERT INTO budgets (account, worker, per_job, most, seller, until) VALUES (?, ?, ?, ?, ?, ?)",
                params![account, worker, per_job, most, seller, until],
            )?;
            Ok(tx.last_insert_rowid())
        })
    }

    pub fn close_budget(&mut self, account: i64, id: i64) -> Result<()> {
        self.change(|tx| {
            let done = tx.execute(
                "UPDATE budgets SET open = 0 WHERE id = ? AND account = ?",
                [id, account],
            )?;
            ensure!(done == 1, refuse("missing", "no such budget"));
            Ok(())
        })
    }

    pub fn ask(&mut self, buyer: i64, version: i64, task: &str) -> Result<i64> {
        digest(task)?;
        self.change(|tx| {
            let v = catalog::version(tx, version)?;
            ensure!(v.state == "active", refuse("denied", "this version is not available"));
            ensure!(v.creator != buyer, refuse("denied", "nobody hires themselves"));
            tx.execute(
                "INSERT INTO hires (buyer, version, seller, task, state) VALUES (?, ?, ?, ?, 'asked')",
                params![buyer, version, v.creator, task],
            )?;
            Ok(tx.last_insert_rowid())
        })
    }

    /// The seller names a price, how long it is valid and how long the work takes.
    pub fn answer(
        &mut self,
        seller: i64,
        id: i64,
        price: i64,
        valid: i64,
        seconds: i64,
    ) -> Result<()> {
        ensure!(
            (1..=1_000_000_000_000).contains(&price) && (60..=31_536_000).contains(&seconds),
            refuse("invalid", "the price or time is out of range")
        );
        self.change(|tx| {
            ensure!(
                get(tx, id)?.seller == seller,
                refuse("missing", "no such job")
            );
            step(tx, id, "asked", "quoted")?;
            tx.execute(
                "UPDATE hires SET price = ?, valid = ?, seconds = ? WHERE id = ?",
                [price, valid, seconds, id],
            )?;
            Ok(())
        })
    }

    /// Say yes to exactly this task at exactly this price. With a budget a
    /// worker can do it; without one only the owner.
    pub fn approve(
        &mut self,
        buyer: i64,
        id: i64,
        task: &str,
        price: i64,
        budget: Option<i64>,
        now: i64,
    ) -> Result<()> {
        self.change(|tx| {
            let h = get(tx, id)?;
            ensure!(h.buyer == buyer, refuse("missing", "no such job"));
            ensure!(
                h.task == task && h.price == Some(price),
                refuse("conflict", "the task or price is not what was approved")
            );
            ensure!(h.valid.is_some_and(|v| now <= v), refuse("stale", "this offer has ended"));
            if let Some(b) = budget {
                let done = tx.execute(
                    "UPDATE budgets SET spent = spent + ?1 WHERE id = ?2 AND account = ?3 AND open = 1
                     AND until > ?4 AND ?1 <= per_job AND ?1 <= most - spent AND (seller IS NULL OR seller = ?5)",
                    params![price, b, buyer, now, h.seller],
                )?;
                ensure!(done == 1, refuse("limit", "this is outside the budget of the worker"));
            }
            step(tx, id, "quoted", "open")?;
            tx.execute(
                "UPDATE hires SET budget = ?, until = ? + seconds WHERE id = ?",
                params![budget, now, id],
            )?;
            ledger::post(tx, &format!("hire:{id}"), "job", now,
                &[usd(&format!("bought:{buyer}"), &format!("held:hire:{id}"), price)])?;
            Ok(())
        })
    }

    pub fn deliver(&mut self, seller: i64, id: i64, result: &str, now: i64) -> Result<()> {
        digest(result)?;
        self.change(|tx| {
            let h = get(tx, id)?;
            ensure!(h.seller == seller, refuse("missing", "no such job"));
            if h.state != "open" && h.result.as_deref() == Some(result) {
                return Ok(());
            }
            ensure!(
                h.until.is_some_and(|u| now <= u),
                refuse("ended", "the time for this job is over")
            );
            step(tx, id, "open", "delivered")?;
            tx.execute(
                "UPDATE hires SET result = ?, until = ? WHERE id = ?",
                params![result, now + policy(tx)?.1.review, id],
            )?;
            Ok(())
        })
    }

    pub fn accept(&mut self, buyer: i64, id: i64, now: i64) -> Result<()> {
        self.change(|tx| {
            let h = get(tx, id)?;
            ensure!(h.buyer == buyer, refuse("missing", "no such job"));
            step(tx, id, "delivered", "released")?;
            finish(tx, &h, h.price.unwrap_or(0), now)
        })
    }

    pub fn complain(&mut self, buyer: i64, id: i64, now: i64) -> Result<()> {
        self.change(|tx| {
            let h = get(tx, id)?;
            ensure!(h.buyer == buyer, refuse("missing", "no such job"));
            ensure!(
                h.until.is_some_and(|u| now <= u),
                refuse("ended", "the time to complain is over")
            );
            step(tx, id, "delivered", "disputed")
        })
    }

    /// An arbiter gives the seller all, a part or nothing.
    pub fn resolve(&mut self, by: i64, id: i64, to_seller: i64, now: i64) -> Result<()> {
        self.change(|tx| {
            catalog::needs_role(tx, by, "arbiter")?;
            let h = get(tx, id)?;
            ensure!(
                by != h.buyer && by != h.seller,
                refuse("denied", "nobody decides their own dispute")
            );
            ensure!(
                (0..=h.price.unwrap_or(0)).contains(&to_seller),
                refuse("invalid", "this is more than the price")
            );
            step(
                tx,
                id,
                "disputed",
                if to_seller == 0 {
                    "refunded"
                } else {
                    "released"
                },
            )?;
            finish(tx, &h, to_seller, now)
        })
    }

    /// Not delivered in time: the buyer is paid back. Delivered and no
    /// complaint in time: the seller is paid.
    pub fn end_jobs(&mut self, now: i64) -> Result<usize> {
        self.change(|tx| {
            let over = tx
                .prepare("SELECT id FROM hires WHERE state IN ('open', 'delivered') AND until < ?")?
                .query_map([now], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<i64>>>()?;
            for id in &over {
                let h = get(tx, *id)?;
                let pay = h.state == "delivered";
                step(tx, *id, &h.state, if pay { "released" } else { "refunded" })?;
                finish(tx, &h, if pay { h.price.unwrap_or(0) } else { 0 }, now)?;
            }
            Ok(over.len())
        })
    }

    pub fn job(&self, account: i64, id: i64) -> Result<Hire> {
        let h = get(&self.0, id)?;
        ensure!(
            account == h.buyer || account == h.seller,
            refuse("missing", "no such job")
        );
        Ok(h)
    }
}
