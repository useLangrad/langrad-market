//! Holder passes, credits, a marketplace and creators' earnings. This is the
//! bookkeeping only: it holds no keys, sends no money and talks to no chain.
//! Prices, shares and levels come from a [`Policy`] that the operator writes;
//! there are no built-in ones.

pub mod apps;
pub mod catalog;
pub mod hire;
pub mod ledger;
pub mod lists;
pub mod onchain;
pub mod package;
pub mod pass;
pub mod pay;
pub mod public;
pub mod record;
pub mod usage;

#[cfg(test)]
mod tests;

use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{fmt, path::Path};

/// An expected "no", with a fixed word that programs can act on
#[derive(Debug)]
pub struct Refused {
    pub code: &'static str,
    pub text: String,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for Refused {}

pub(crate) fn refuse(code: &'static str, text: &str) -> Refused {
    Refused {
        code,
        text: text.into(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Level {
    pub name: String,
    /// Smallest balance, in billionths of a token
    pub from: i64,
    pub daily_units: i64,
}

/// Parts of each charge, such as 50, 30, 15 and 5
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Shares {
    pub creator: i64,
    pub compute: i64,
    pub langrad: i64,
    pub fund: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// Where people sign in, and the number of the chain
    pub site: String,
    pub chain: u64,
    /// Addresses of the token and of the contracts that take payments and pay
    /// out. Each is empty until it exists; what needs it is refused until then.
    pub token: String,
    pub checkout: String,
    pub payouts: String,
    /// What one service unit costs, in millionths of a dollar
    pub unit: i64,
    /// From the lowest to the highest
    pub levels: Vec<Level>,
    pub paid: Shares,
    /// For calls the fund pays. Nothing may flow back to the fund.
    pub sponsored: Shares,
    /// For sold licences and hired work; no computer is involved.
    pub sale: Shares,
    /// Seconds an earning waits before it can be paid out
    pub hold: i64,
    /// Smallest payout, in millionths of a dollar
    pub least_payout: i64,
    /// Seconds a buyer has to look at delivered work
    pub review: i64,
    /// Seconds a price quote is valid
    pub quote: i64,
    /// Seconds after which a price or a balance is too old to use
    pub fresh: i64,
}

impl Policy {
    fn check(&self) -> Result<()> {
        for s in [&self.paid, &self.sponsored, &self.sale] {
            let all = [s.creator, s.compute, s.langrad, s.fund];
            ensure!(
                all.iter().all(|x| (0..=1_000_000).contains(x)) && all.iter().sum::<i64>() > 0,
                "shares must be parts of 0 or more, and not all 0"
            );
        }
        ensure!(
            self.sponsored.fund == 0,
            "calls paid by the fund must not pay the fund"
        );
        ensure!(self.sale.compute == 0, "a sale has no computer to pay");
        ensure!(
            self.unit > 0
                && self.hold >= 0
                && self.least_payout >= 0
                && self.review > 0
                && self.quote > 0
                && self.fresh > 0,
            "the unit price and the times must be above zero"
        );
        ensure!(
            self.levels
                .windows(2)
                .all(|w| w[0].from < w[1].from && w[0].daily_units <= w[1].daily_units)
                && self.levels.iter().all(|l| l.from > 0 && l.daily_units >= 0),
            "levels must go from the lowest to the highest"
        );
        for at in [&self.token, &self.checkout, &self.payouts] {
            if !at.is_empty() {
                chain::value::address(at)?;
            }
        }
        ensure!(
            !self.token.is_empty() || (self.checkout.is_empty() && self.payouts.is_empty()),
            "the contracts for payments need the address of the token"
        );
        Ok(())
    }
}

/// The official token, from the one file that names it. Empty until it is
/// launched; `tools/set-token.sh` writes it after looking at the chain.
pub fn official_token() -> &'static str {
    include_str!("../../../token.address").trim()
}

/// The address, or a clear no while there is none
pub(crate) fn there(at: &str) -> Result<&str> {
    ensure!(
        !at.is_empty(),
        refuse(
            "closed",
            "this opens when the token and its contracts are there"
        )
    );
    Ok(at)
}

pub struct Market(pub(crate) Connection);

pub(crate) fn random(prefix: &str) -> Result<String> {
    let mut b = [0; 16];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    Ok(prefix.to_string() + &b.iter().map(|x| format!("{x:02x}")).collect::<String>())
}

pub(crate) fn policy(db: &Connection) -> Result<(i64, Policy)> {
    let (id, text): (i64, String) = db
        .query_row(
            "SELECT id, content FROM policies ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| refuse("off", "the operator has not set prices and shares"))?;
    Ok((id, serde_json::from_str(&text)?))
}

pub(crate) fn policy_of(db: &Connection, id: i64) -> Result<Policy> {
    let text: String = db.query_row("SELECT content FROM policies WHERE id = ?", [id], |r| {
        r.get(0)
    })?;
    Ok(serde_json::from_str(&text)?)
}

/// A name that people choose: short, and nothing that can be mistaken.
pub(crate) fn plain_name(name: &str) -> Result<&str> {
    ensure!(
        (2..=40).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !name.starts_with('-')
            && !name.ends_with('-'),
        refuse(
            "invalid",
            "a name has 2 to 40 small letters, digits or hyphens"
        )
    );
    Ok(name)
}

impl Market {
    pub fn open(home: &Path) -> Result<Self> {
        let tables = [
            ledger::TABLES,
            "CREATE TABLE policies (id INTEGER PRIMARY KEY, content TEXT NOT NULL, at INTEGER NOT NULL) STRICT;",
            pass::TABLES,
            catalog::TABLES,
            usage::TABLES,
            pay::TABLES,
            onchain::TABLES,
            hire::TABLES,
        ]
        .concat();
        Ok(Self(learn::open_private(
            &home.join("market.db"),
            &[
                &tables,
                &[catalog::MORE, apps::TABLES].concat(),
                record::MORE,
            ],
        )?))
    }

    /// All or nothing, and only one writer at a time
    pub(crate) fn change<T>(&mut self, f: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let out = f(&tx)?;
        tx.commit().context("saving")?;
        Ok(out)
    }

    /// New rules count from now on. What was promised before stays as it was.
    pub fn set_policy(&mut self, p: &Policy, now: i64) -> Result<i64> {
        p.check()?;
        self.change(|tx| {
            tx.execute(
                "INSERT INTO policies (content, at) VALUES (?, ?)",
                (serde_json::to_string(p)?, now),
            )?;
            Ok(tx.last_insert_rowid())
        })
    }

    pub fn policy(&self) -> Result<Policy> {
        Ok(policy(&self.0)?.1)
    }

    pub fn audit(&self) -> Result<()> {
        ledger::audit(&self.0)
    }

    pub fn balance(&self, account: &str, asset: &str) -> Result<i64> {
        ledger::balance(&self.0, account, asset)
    }
}
