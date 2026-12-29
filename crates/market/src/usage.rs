//! Paying for calls: put the most it can cost aside, run, then take what was
//! really used, once. Also what creators and computers earn from it.

use crate::{
    Market, Policy, Shares, catalog, ledger, ledger::usd, pass, policy, policy_of, refuse,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

pub const TABLES: &str = "
    CREATE TABLE requests (
        id TEXT PRIMARY KEY, account INTEGER NOT NULL REFERENCES accounts,
        version INTEGER NOT NULL REFERENCES versions, computer INTEGER NOT NULL REFERENCES accounts,
        policy INTEGER NOT NULL REFERENCES policies, unit INTEGER NOT NULL, grant_ INTEGER REFERENCES grants,
        asked INTEGER NOT NULL, sponsored INTEGER NOT NULL, paid INTEGER NOT NULL,
        used INTEGER, state TEXT NOT NULL CHECK (state IN ('reserved', 'settled', 'released')),
        at INTEGER NOT NULL, settled INTEGER
    ) STRICT;
    CREATE TABLE charges (
        source TEXT PRIMARY KEY, journal INTEGER NOT NULL REFERENCES journal,
        buyer INTEGER NOT NULL REFERENCES accounts, held TEXT NOT NULL, back TEXT NOT NULL,
        ready INTEGER NOT NULL,
        state TEXT NOT NULL CHECK (state IN ('good', 'disputed', 'upheld', 'reversed')),
        shared INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    CREATE TABLE earnings (
        source TEXT NOT NULL REFERENCES charges, account INTEGER NOT NULL REFERENCES accounts,
        role TEXT NOT NULL CHECK (role IN ('creator', 'compute')), amount INTEGER NOT NULL,
        ready INTEGER NOT NULL, batch INTEGER REFERENCES batches,
        PRIMARY KEY (source, role)
    ) STRICT;";

#[derive(Debug, Serialize, PartialEq)]
pub struct Receipt {
    pub id: String,
    /// `creator/name@v3`
    pub version: String,
    pub state: String,
    pub reserved: i64,
    pub used: i64,
    /// Units the fund paid, and millionths of a dollar the person paid
    pub included: i64,
    pub charged: i64,
    pub at: i64,
}

#[derive(Debug, Serialize, Default, PartialEq)]
pub struct Earned {
    /// Still in the waiting time, or disputed
    pub waiting: i64,
    pub ready: i64,
    pub on_the_way: i64,
    pub paid: i64,
    pub reversed: i64,
    /// How much of it all the fund paid
    pub sponsored: i64,
}

fn part(amount: i64, part: i64, all: i64) -> i64 {
    // Never larger than `amount`, so it always fits again.
    (i128::from(amount) * i128::from(part) / i128::from(all)) as i64
}

/// The shares of the fund and of Langrad wait too, so that paying a buyer back
/// never fails because they were already spent.
pub(crate) fn free_shares(db: &Connection, now: i64) -> Result<()> {
    let ready = db
        .prepare(
            "SELECT c.source, substr(p.account, 7), p.amount FROM charges c JOIN postings p ON p.journal = c.journal
             WHERE c.shared = 0 AND c.ready <= ? AND c.state IN ('good', 'upheld') AND p.account LIKE 'later:%'",
        )?
        .query_map([now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<Vec<(String, String, i64)>>>()?;
    for (source, to, amount) in ready {
        ledger::post(
            db,
            &format!("share:{to}:{source}"),
            "share",
            now,
            &[usd(&format!("later:{to}"), &to, amount)],
        )?;
        db.execute("UPDATE charges SET shared = 1 WHERE source = ?", [source])?;
    }
    Ok(())
}

/// Divide money that is already held. What rounding leaves over goes to
/// Langrad's account, so that the parts are always exactly the whole.
#[allow(clippy::too_many_arguments)]
pub(crate) fn charge(
    db: &Connection,
    p: &Policy,
    source: &str,
    amount: i64,
    s: &Shares,
    creator: i64,
    computer: Option<i64>,
    buyer: i64,
    back: &str,
    now: i64,
) -> Result<()> {
    let all = s.creator + s.compute + s.langrad + s.fund;
    let made = part(amount, s.creator, all);
    let ran = part(amount, s.compute, all);
    let fund = part(amount, s.fund, all);
    let held = format!("held:{source}");
    let (c, m) = (
        format!("creator:{creator}"),
        format!("compute:{}", computer.unwrap_or(0)),
    );
    let ran = if computer.is_some() { ran } else { 0 };
    let journal = ledger::post(
        db,
        &format!("charge:{source}"),
        "charge",
        now,
        &[
            usd(&held, &c, made),
            usd(&held, &m, ran),
            usd(&held, "later:fund", fund),
            usd(&held, "later:langrad", amount - made - ran - fund),
        ],
    )?;
    let ready = now + p.hold;
    db.execute(
        "INSERT INTO charges VALUES (?, ?, ?, ?, ?, ?, 'good', 0)",
        params![source, journal, buyer, held, back, ready],
    )?;
    for (account, role, amount) in [(Some(creator), "creator", made), (computer, "compute", ran)] {
        if let Some(account) = account.filter(|_| amount > 0) {
            db.execute(
                "INSERT INTO earnings (source, account, role, amount, ready) VALUES (?, ?, ?, ?, ?)",
                params![source, account, role, amount, ready],
            )?;
        }
    }
    Ok(())
}

impl Market {
    /// Money for included calls, from outside or from Langrad's own margin
    pub fn add_to_fund(
        &mut self,
        key: &str,
        amount: i64,
        from_margin: bool,
        now: i64,
    ) -> Result<()> {
        let from = if from_margin {
            "langrad"
        } else {
            ledger::OUTSIDE
        };
        self.change(|tx| {
            ledger::post(
                tx,
                &format!("fund:{key}"),
                "fund",
                now,
                &[usd(from, "fund", amount)],
            )?;
            Ok(())
        })
    }

    /// Put aside the most this call can cost. Included units go first. Bought
    /// credits are touched only up to `may_pay`, in millionths of a dollar.
    #[allow(clippy::too_many_arguments)]
    pub fn reserve(
        &mut self,
        id: &str,
        account: i64,
        version: i64,
        computer: i64,
        units: i64,
        may_pay: i64,
        now: i64,
    ) -> Result<Receipt> {
        ensure!(
            (1..=1_000_000_000_000).contains(&units) && may_pay >= 0,
            refuse("invalid", "the size of this request is out of range")
        );
        ensure!(
            (8..=100).contains(&id.len()),
            refuse("invalid", "the request needs an id")
        );
        self.change(|tx| {
            let old: Option<(i64, i64, i64)> = tx
                .query_row("SELECT account, version, asked FROM requests WHERE id = ?", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .optional()?;
            if let Some(old) = old {
                ensure!(
                    old == (account, version, units),
                    refuse("conflict", "this id was used for another request")
                );
                return receipt(tx, id);
            }
            let v = catalog::version(tx, version)?;
            ensure!(v.state == "active", refuse("denied", "this version is not available"));
            ensure!(
                v.creator != account,
                refuse("denied", "this is your own worker. Run it on your computer for free")
            );
            pass::wallet_of(tx, account)?;
            pass::wallet_of(tx, computer)?;
            let (policy, p) = policy(tx)?;
            let today = pass::today(tx, account, now)?
                .filter(|_| v.sponsored && computer != account);
            let unit = today.map_or(p.unit, |t| t.1);
            let free = today.map_or(0, |t| (t.2 / unit).min(units));
            let pay = (units - free).checked_mul(unit).context("out of range")?;
            ensure!(
                pay <= may_pay,
                refuse("limit", "not enough included units are left today, and paying was not allowed for this much")
            );
            tx.execute(
                "INSERT INTO requests (id, account, version, computer, policy, unit, grant_, asked, sponsored, paid, state, at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'reserved', ?)",
                params![id, account, version, computer, policy, unit, today.map(|t| t.0), units,
                        free, units - free, now],
            )?;
            let (grant, a, b) = (
                format!("grant:{}", today.map_or(0, |t| t.0)),
                format!("held:{id}:included"),
                format!("held:{id}:paid"),
            );
            let bought = format!("bought:{account}");
            ledger::post(tx, &format!("reserve:{id}"), "reserve", now,
                &[usd(&grant, &a, free * unit), usd(&bought, &b, pay)])?;
            receipt(tx, id)
        })
    }

    /// Take what was used and give the rest back. The same report again
    /// changes nothing; 0 means that nothing was delivered.
    pub fn settle(&mut self, id: &str, used: i64, now: i64) -> Result<Receipt> {
        self.change(|tx| {
            type Row = (i64, i64, i64, i64, i64, Option<i64>, i64, i64, String, Option<i64>);
            let (account, version, computer, policy, unit, grant, free, paid, state, before): Row = tx
                .query_row(
                    "SELECT account, version, computer, policy, unit, grant_, sponsored, paid, state, used
                     FROM requests WHERE id = ?",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?,
                            r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?)),
                )
                .optional()?
                .ok_or_else(|| refuse("missing", "no such request"))?;
            if state != "reserved" {
                ensure!(
                    before == Some(used),
                    refuse("conflict", "this request was already settled with another amount")
                );
                return receipt(tx, id);
            }
            ensure!(
                (0..=free + paid).contains(&used),
                refuse("invalid", "more was reported than was reserved")
            );
            let p = policy_of(tx, policy)?;
            let v = catalog::version(tx, version)?;
            let (free_used, paid_used) = (used.min(free), used - used.min(free));
            // A day that has ended takes nothing back; its money is the fund's.
            let open: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM grants WHERE id = ? AND closed = 0)",
                [grant],
                |r| r.get(0),
            )?;
            let grant = if open { format!("grant:{}", grant.unwrap_or(0)) } else { "fund".into() };
            let bought = format!("bought:{account}");
            let (a, b) = (format!("{id}:included"), format!("{id}:paid"));
            ledger::post(tx, &format!("release:{id}"), "release", now, &[
                usd(&format!("held:{a}"), &grant, (free - free_used) * unit),
                usd(&format!("held:{b}"), &bought, (paid - paid_used) * unit),
            ])?;
            if free_used > 0 {
                charge(tx, &p, &a, free_used * unit, &p.sponsored, v.creator, Some(computer),
                       account, "fund", now)?;
            }
            if paid_used > 0 {
                charge(tx, &p, &b, paid_used * unit, &p.paid, v.creator, Some(computer),
                       account, &bought, now)?;
            }
            tx.execute(
                "UPDATE requests SET used = ?, state = ?, settled = ? WHERE id = ?",
                params![used, if used == 0 { "released" } else { "settled" }, now, id],
            )?;
            receipt(tx, id)
        })
    }

    /// Requests that were never settled, for example after a crash
    pub fn unfinished(&self, before: i64) -> Result<Vec<String>> {
        let mut q = self
            .0
            .prepare("SELECT id FROM requests WHERE state = 'reserved' AND at < ? ORDER BY at")?;
        let ids = q.query_map([before], |r| r.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    pub fn receipts(&self, account: i64) -> Result<Vec<Receipt>> {
        let mut q = self
            .0
            .prepare("SELECT id FROM requests WHERE account = ? ORDER BY at DESC, id LIMIT 100")?;
        let ids = q
            .query_map([account], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        ids.iter().map(|id| receipt(&self.0, id)).collect()
    }

    /// The buyer says that something was wrong. The money waits.
    pub fn dispute(&mut self, buyer: i64, source: &str, now: i64) -> Result<()> {
        self.change(|tx| {
            let done = tx.execute(
                "UPDATE charges SET state = 'disputed'
                 WHERE source = ? AND buyer = ? AND state = 'good' AND ready > ?",
                params![source, buyer, now],
            )?;
            ensure!(
                done == 1,
                refuse(
                    "conflict",
                    "this cannot be disputed: unknown, too late, or already decided"
                )
            );
            Ok(())
        })
    }

    /// A person who is not part of it decides.
    pub fn decide(&mut self, by: i64, source: &str, pay_back: bool, now: i64) -> Result<()> {
        self.change(|tx| {
            catalog::needs_role(tx, by, "arbiter")?;
            let (journal, buyer, held, back, state): (i64, i64, String, String, String) = tx
                .query_row(
                    "SELECT journal, buyer, held, back, state FROM charges WHERE source = ?",
                    [source],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?
                .ok_or_else(|| refuse("missing", "no such charge"))?;
            let earns: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM earnings WHERE source = ? AND account = ?)",
                params![source, by],
                |r| r.get(0),
            )?;
            ensure!(
                by != buyer && !earns,
                refuse("denied", "nobody decides their own dispute")
            );
            ensure!(
                state == "disputed",
                refuse("conflict", "this is not disputed")
            );
            if pay_back {
                ledger::reverse(
                    tx,
                    journal,
                    &format!("back:{source}"),
                    now,
                    &[(&held, &back)],
                )?;
            }
            tx.execute(
                "UPDATE charges SET state = ? WHERE source = ?",
                params![if pay_back { "reversed" } else { "upheld" }, source],
            )?;
            Ok(())
        })
    }

    pub fn earned(&self, account: i64, now: i64) -> Result<Earned> {
        let mut q = self.0.prepare(
            "SELECT e.amount, e.ready, c.state, b.state, c.back = 'fund'
             FROM earnings e JOIN charges c USING (source) LEFT JOIN batches b ON b.id = e.batch
             WHERE e.account = ?",
        )?;
        let mut rows = q.query([account])?;
        let mut out = Earned::default();
        while let Some(r) = rows.next()? {
            let (amount, ready, state): (i64, i64, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
            let batch: Option<String> = r.get(3)?;
            let place = match (&*state, batch.as_deref()) {
                ("reversed", _) => &mut out.reversed,
                (_, Some("confirmed")) => &mut out.paid,
                (_, Some(_)) => &mut out.on_the_way,
                ("disputed", _) => &mut out.waiting,
                _ if ready > now => &mut out.waiting,
                _ => &mut out.ready,
            };
            *place += amount;
            if r.get(4)? && state != "reversed" {
                out.sponsored += amount;
            }
        }
        Ok(out)
    }
}

fn receipt(db: &Connection, id: &str) -> Result<Receipt> {
    Ok(db.query_row(
        "SELECT r.id, v.listing || '@v' || v.n, r.state, r.asked, coalesce(r.used, 0),
                min(coalesce(r.used, 0), r.sponsored),
                max(coalesce(r.used, 0) - r.sponsored, 0) * r.unit, r.at
         FROM requests r JOIN versions v ON v.id = r.version WHERE r.id = ?",
        [id],
        |r| {
            Ok(Receipt {
                id: r.get(0)?,
                version: r.get(1)?,
                state: r.get(2)?,
                reserved: r.get(3)?,
                used: r.get(4)?,
                included: r.get(5)?,
                charged: r.get(6)?,
                at: r.get(7)?,
            })
        },
    )?)
}
