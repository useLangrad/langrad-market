//! Totals that anyone may see. They are added up over whole days that have
//! ended, and a day with few people shows no numbers, so that nobody can be
//! recognised.

use crate::{Market, ledger, pass::DAY, refuse};
use anyhow::{Result, ensure};
use rusqlite::params;
use serde::Serialize;

/// Fewer people than this in a day are not shown.
const PEOPLE: i64 = 5;

/// Everything in millionths of a dollar, from Langrad's own books. Only the
/// payouts can also be checked on the chain, by their transactions.
#[derive(Debug, Serialize, PartialEq)]
pub struct Totals {
    pub day: i64,
    /// `None` when fewer than five people were active
    pub people: Option<i64>,
    pub charged: Option<i64>,
    pub creators: Option<i64>,
    pub computers: Option<i64>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Fund {
    pub free: i64,
    /// Promised to people for today
    pub promised: i64,
    /// Aside for calls that run now
    pub reserved: i64,
    /// Used by included calls since the beginning, without what was paid back
    pub used: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct PaidOut {
    pub tx: String,
    pub usd: i64,
    /// In billionths of a token
    pub tokens: i64,
}

impl Market {
    pub fn public_day(&self, day: i64, now: i64) -> Result<Totals> {
        ensure!(
            day < now.div_euclid(DAY),
            refuse("wait", "this day has not ended yet")
        );
        let (from, to) = (day * DAY, (day + 1) * DAY);
        let kept = "FROM charges c JOIN journal j ON j.id = c.journal
                    WHERE c.state <> 'reversed' AND j.at >= ? AND j.at < ?";
        let people: i64 = self.0.query_row(
            &format!("SELECT count(DISTINCT c.buyer) {kept}"),
            [from, to],
            |r| r.get(0),
        )?;
        let sum = |account: &str| -> Result<Option<i64>> {
            let all = self.0.query_row(
                &format!(
                    "SELECT coalesce(sum(p.amount), 0) FROM postings p WHERE p.amount > 0
                     AND p.account LIKE ? AND p.journal IN (SELECT c.journal {kept})"
                ),
                params![account, from, to],
                |r| r.get(0),
            )?;
            Ok((people >= PEOPLE).then_some(all))
        };
        Ok(Totals {
            day,
            people: (people >= PEOPLE).then_some(people),
            charged: sum("%")?,
            creators: sum("creator:%")?,
            computers: sum("compute:%")?,
        })
    }

    pub fn public_fund(&self) -> Result<Fund> {
        let like = |account: &str| -> Result<i64> {
            Ok(self.0.query_row(
                "SELECT coalesce(sum(amount), 0) FROM balances WHERE asset = 'usd' AND account LIKE ?",
                [account],
                |r| r.get(0),
            )?)
        };
        Ok(Fund {
            free: ledger::balance(&self.0, "fund", ledger::USD)?,
            promised: like("grant:%")?,
            reserved: like("held:%:included")?,
            used: self.0.query_row(
                "SELECT coalesce(sum(p.amount), 0) FROM charges c JOIN postings p ON p.journal = c.journal
                 WHERE c.back = 'fund' AND c.state <> 'reversed' AND p.amount > 0",
                [],
                |r| r.get(0),
            )?,
        })
    }

    /// Finished payouts and the transaction where each can be checked
    pub fn public_payouts(&self) -> Result<Vec<PaidOut>> {
        let mut q = self.0.prepare(
            "SELECT b.tx, sum(l.usd), sum(l.tokens) FROM batches b JOIN lines l ON l.batch = b.id
             WHERE b.state = 'confirmed' GROUP BY b.id ORDER BY b.id DESC LIMIT 100",
        )?;
        let rows = q.query_map([], |r| {
            Ok(PaidOut {
                tx: r.get(0)?,
                usd: r.get(1)?,
                tokens: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
