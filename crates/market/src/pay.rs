//! Buying credits with the token, and paying out what was earned. The chain is
//! read by the caller; here is only decided what a payment means.

use crate::{
    Market,
    catalog::needs_role,
    ledger,
    ledger::{Move, OUTSIDE, TOKEN, usd},
    pass::wallet_of,
    policy, random, refuse, there,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::collections::BTreeMap;

pub const TABLES: &str = "
    CREATE TABLE quotes (
        id TEXT PRIMARY KEY, account INTEGER NOT NULL REFERENCES accounts, wallet TEXT NOT NULL,
        usd INTEGER NOT NULL, tokens INTEGER NOT NULL, price_usd INTEGER NOT NULL,
        price_tokens INTEGER NOT NULL, price_from TEXT NOT NULL, until INTEGER NOT NULL,
        paid INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    CREATE TABLE payments (
        chain INTEGER NOT NULL, tx TEXT NOT NULL, place INTEGER NOT NULL, quote TEXT NOT NULL,
        payer TEXT NOT NULL, tokens INTEGER NOT NULL, problem TEXT, at INTEGER NOT NULL,
        PRIMARY KEY (chain, tx, place)
    ) STRICT;
    CREATE TABLE batches (
        id INTEGER PRIMARY KEY, state TEXT NOT NULL
            CHECK (state IN ('proposed', 'approved', 'submitted', 'confirmed', 'cancelled')),
        proposer INTEGER NOT NULL REFERENCES accounts, approver INTEGER REFERENCES accounts,
        price_usd INTEGER NOT NULL, price_tokens INTEGER NOT NULL, price_from TEXT NOT NULL,
        number TEXT UNIQUE, tx TEXT, at INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE lines (
        batch INTEGER NOT NULL REFERENCES batches, account INTEGER NOT NULL REFERENCES accounts,
        wallet TEXT NOT NULL, usd INTEGER NOT NULL, tokens INTEGER NOT NULL, PRIMARY KEY (batch, account)
    ) STRICT;";

/// `usd` millionths of a dollar for `tokens` billionths of a token
#[derive(Debug, Clone)]
pub struct Price {
    pub usd: i64,
    pub tokens: i64,
    pub seen: i64,
    pub from: String,
}

impl Price {
    fn check(&self, fresh: i64, now: i64) -> Result<()> {
        ensure!(
            self.usd > 0 && self.tokens > 0 && !self.from.is_empty(),
            refuse("invalid", "this price cannot be used")
        );
        ensure!(
            self.seen <= now && now - self.seen <= fresh,
            refuse("stale", "the price is too old")
        );
        Ok(())
    }

    fn tokens(&self, usd: i64, up: bool) -> Result<i64> {
        let (a, b) = (
            i128::from(usd) * i128::from(self.tokens),
            i128::from(self.usd),
        );
        i64::try_from(if up { (a + b - 1) / b } else { a / b })
            .context("this amount is out of range")
    }
}

#[derive(Debug, Serialize)]
pub struct Quote {
    /// The order number that goes on the chain, 32 bytes
    pub id: String,
    pub wallet: String,
    pub usd: i64,
    pub tokens: i64,
    pub until: i64,
}

/// A payment that the chain says is final
#[derive(Debug, Clone)]
pub struct Seen {
    pub chain: u64,
    pub contract: String,
    pub token: String,
    pub tx: String,
    /// Which event of the transaction
    pub place: u64,
    pub order: String,
    pub payer: String,
    /// In the smallest part of a token with 18 places
    pub amount: u128,
    /// Time of the block
    pub at: i64,
    pub last: bool,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Credited {
        account: i64,
        usd: i64,
    },
    /// The money arrived but fits no open quote. A person must look at it.
    Problem(String),
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Line {
    pub wallet: String,
    pub usd: i64,
    pub tokens: i64,
}

/// The chain counts a billion times finer than our books.
pub(crate) const SMALLEST: u128 = 1_000_000_000;

impl Market {
    pub fn quote(&mut self, account: i64, dollars: i64, price: &Price, now: i64) -> Result<Quote> {
        ensure!(
            (10_000..=100_000_000_000).contains(&dollars),
            refuse("invalid", "choose between 1 cent and 100000 dollars")
        );
        self.change(|tx| {
            let p = policy(tx)?.1;
            there(&p.checkout)?;
            price.check(p.fresh, now)?;
            let q = Quote {
                id: random("0x")? + &random("")?,
                wallet: wallet_of(tx, account)?,
                usd: dollars,
                tokens: price.tokens(dollars, true)?,
                until: now + p.quote,
            };
            tx.execute(
                "INSERT INTO quotes VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0)",
                params![
                    q.id,
                    account,
                    q.wallet,
                    q.usd,
                    q.tokens,
                    price.usd,
                    price.tokens,
                    price.from,
                    q.until
                ],
            )?;
            Ok(q)
        })
    }

    /// Credit a payment once. Reading the same event again answers the same.
    pub fn payment(&mut self, s: &Seen, now: i64) -> Result<Outcome> {
        ensure!(s.last, refuse("wait", "this payment is not final yet"));
        self.change(|tx| {
            let p = policy(tx)?.1;
            there(&p.checkout)?;
            let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
            // Anyone can make a contract that writes such an event.
            ensure!(
                s.chain == p.chain && same(&s.contract, &p.checkout) && same(&s.token, &p.token),
                refuse("denied", "this is not a payment to Langrad")
            );
            let tx_id = s.tx.to_lowercase();
            let row = tx
                .query_row(
                    "SELECT p.problem, q.account, q.usd FROM payments p LEFT JOIN quotes q ON q.id = p.quote
                     WHERE p.chain = ? AND p.tx = ? AND p.place = ?",
                    params![s.chain as i64, tx_id, s.place as i64],
                    |r| Ok((r.get::<_, Option<String>>(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            match row {
                Some((Some(problem), _, _)) => return Ok(Outcome::Problem(problem)),
                Some((None, Some(account), Some(usd))) => return Ok(Outcome::Credited { account, usd }),
                _ => {}
            }
            let order = s.order.to_lowercase();
            type Row = (i64, String, i64, i64, i64, bool);
            let quote: Option<Row> = tx
                .query_row(
                    "SELECT account, wallet, usd, tokens, until, paid FROM quotes WHERE id = ?",
                    [&order],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
                )
                .optional()?;
            let problem = match &quote {
                None => Some("unknown order"),
                Some(q) if !same(&q.1, &s.payer) => Some("paid from another wallet"),
                Some(q) if s.amount != q.3 as u128 * SMALLEST => Some("wrong amount"),
                Some(q) if s.at > q.4 => Some("paid after the quote ended"),
                Some(q) if q.5 => Some("this order was already paid"),
                _ => None,
            };
            let tokens = i64::try_from(s.amount / SMALLEST).context("this amount is out of range")?;
            tx.execute(
                "INSERT INTO payments VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                params![s.chain as i64, tx_id, s.place as i64, order, s.payer.to_lowercase(), tokens, problem, now],
            )?;
            let key = format!("payment:{}:{tx_id}:{}", s.chain, s.place);
            let to = if problem.is_some() { "unclear" } else { "treasury" };
            let arrived = Move { from: OUTSIDE, to, asset: TOKEN, amount: tokens };
            if let Some(why) = problem {
                ledger::post(tx, &key, "unclear payment", now, &[arrived])?;
                return Ok(Outcome::Problem(why.into()));
            }
            let (account, _, dollars, ..) = quote.context("quote")?;
            // The two sides of the exchange belong to one event.
            ledger::post(tx, &key, "credits bought", now,
                &[arrived, usd(OUTSIDE, &format!("bought:{account}"), dollars)])?;
            tx.execute("UPDATE quotes SET paid = 1 WHERE id = ?", [&order])?;
            Ok(Outcome::Credited { account, usd: dollars })
        })
    }

    /// Collect everything that is ready into one batch. Nothing leaves yet.
    pub fn propose_payout(&mut self, by: i64, price: &Price, now: i64) -> Result<Option<i64>> {
        self.change(|tx| {
            needs_role(tx, by, "payer")?;
            let p = policy(tx)?.1;
            there(&p.payouts)?;
            price.check(p.fresh, now)?;
            let ready = tx
                .prepare(
                    "SELECT e.source, e.role, e.account, e.amount FROM earnings e JOIN charges c USING (source)
                     WHERE e.batch IS NULL AND e.ready <= ? AND c.state IN ('good', 'upheld')",
                )?
                .query_map([now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<Vec<(String, String, i64, i64)>>>()?;
            let mut sums: BTreeMap<i64, i64> = BTreeMap::new();
            for r in &ready {
                *sums.entry(r.2).or_default() += r.3;
            }
            // The contract takes 200 people at once and nobody with nothing.
            let mut left = 200;
            let mut out_of_range = Ok(());
            sums.retain(|_, a| {
                let tokens = price.tokens(*a, false).unwrap_or_else(|e| {
                    out_of_range = Err(e);
                    0
                });
                let take = *a >= p.least_payout && tokens > 0 && left > 0;
                left -= i32::from(take);
                take
            });
            out_of_range?;
            if sums.is_empty() {
                return Ok(None);
            }
            tx.execute(
                "INSERT INTO batches (state, proposer, price_usd, price_tokens, price_from, at)
                 VALUES ('proposed', ?, ?, ?, ?, ?)",
                params![by, price.usd, price.tokens, price.from, now],
            )?;
            let id = tx.last_insert_rowid();
            let to = format!("payout:{id}");
            let mut from = Vec::new();
            for (source, role, account, amount) in &ready {
                if sums.contains_key(account) {
                    tx.execute(
                        "UPDATE earnings SET batch = ? WHERE source = ? AND role = ?",
                        params![id, source, role],
                    )?;
                    from.push((format!("{role}:{account}"), *amount));
                }
            }
            let mut moves: Vec<Move> = from.iter().map(|(f, a)| usd(f, &to, *a)).collect();
            for (account, amount) in &sums {
                let tokens = price.tokens(*amount, false)?;
                tx.execute(
                    "INSERT INTO lines VALUES (?, ?, ?, ?, ?)",
                    params![id, account, wallet_of(tx, *account)?, amount, tokens],
                )?;
                moves.push(Move { from: "treasury", to: &to, asset: TOKEN, amount: tokens });
            }
            ledger::post(tx, &format!("payout:{id}"), "payout proposed", now, &moves)?;
            Ok(Some(id))
        })
    }

    pub fn payout_lines(&self, batch: i64) -> Result<Vec<Line>> {
        let mut q = self
            .0
            .prepare("SELECT wallet, usd, tokens FROM lines WHERE batch = ? ORDER BY wallet")?;
        let rows = q.query_map([batch], |r| {
            Ok(Line {
                wallet: r.get(0)?,
                usd: r.get(1)?,
                tokens: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Somebody else than the proposer, and nobody who is paid by it
    pub fn approve_payout(&mut self, by: i64, batch: i64) -> Result<()> {
        self.change(|tx| {
            needs_role(tx, by, "payer")?;
            let paid: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM lines WHERE batch = ? AND account = ?)",
                [batch, by],
                |r| r.get(0),
            )?;
            ensure!(!paid, refuse("denied", "nobody approves their own payout"));
            let done = tx.execute(
                "UPDATE batches SET state = 'approved', approver = ?1
                 WHERE id = ?2 AND state = 'proposed' AND proposer <> ?1",
                [by, batch],
            )?;
            ensure!(
                done == 1,
                refuse("denied", "a second person must approve a proposed payout")
            );
            Ok(())
        })
    }

    /// The final chain says that this batch was paid.
    pub(crate) fn payout_done(
        &mut self,
        batch: i64,
        tx_id: &str,
        tokens: i64,
        now: i64,
    ) -> Result<()> {
        self.change(|tx| {
            let (state, sum): (String, i64) = tx.query_row(
                "SELECT state, (SELECT sum(tokens) FROM lines WHERE batch = b.id) FROM batches b WHERE id = ?",
                [batch],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if state == "confirmed" {
                return Ok(());
            }
            ensure!(
                state == "submitted" && sum == tokens,
                "payout {batch} on the chain is not the one in the books. Stop and look at it"
            );
            let from = format!("payout:{batch}");
            let dollars = ledger::balance(tx, &from, ledger::USD)?;
            ledger::post(tx, &format!("paid:{batch}"), "payout paid", now, &[
                usd(&from, OUTSIDE, dollars),
                Move { from: &from, to: OUTSIDE, asset: TOKEN, amount: tokens },
            ])?;
            tx.execute(
                "UPDATE batches SET state = 'confirmed', tx = ? WHERE id = ?",
                params![tx_id.to_lowercase(), batch],
            )?;
            Ok(())
        })
    }

    /// The final chain says that this batch can never be paid.
    pub(crate) fn payout_stopped(&mut self, batch: i64, now: i64) -> Result<()> {
        self.change(|tx| give_back(tx, batch, "submitted", now))
    }

    /// Only before its calls were handed out: after that it could still be
    /// paid on the chain, and must be cancelled there.
    pub fn cancel_payout(&mut self, by: i64, batch: i64, now: i64) -> Result<()> {
        self.change(|tx| {
            needs_role(tx, by, "payer")?;
            let state: Option<String> = tx
                .query_row("SELECT state FROM batches WHERE id = ?", [batch], |r| {
                    r.get(0)
                })
                .optional()?;
            match state.as_deref() {
                Some(s @ ("proposed" | "approved")) => give_back(tx, batch, s, now),
                _ => Err(refuse(
                    "conflict",
                    "this payout can only be cancelled on the chain now",
                )
                .into()),
            }
        })
    }
}

fn give_back(tx: &Connection, batch: i64, from: &str, now: i64) -> Result<()> {
    let done = tx.execute(
        "UPDATE batches SET state = 'cancelled' WHERE id = ? AND state = ?",
        params![batch, from],
    )?;
    if done == 0 {
        let state: String =
            tx.query_row("SELECT state FROM batches WHERE id = ?", [batch], |r| {
                r.get(0)
            })?;
        ensure!(
            state == "cancelled",
            "payout {batch} was cancelled on the chain but is {state} in the books"
        );
        return Ok(());
    }
    let journal = tx.query_row(
        "SELECT id FROM journal WHERE key = ?",
        [format!("payout:{batch}")],
        |r| r.get(0),
    )?;
    ledger::reverse(tx, journal, &format!("cancel:{batch}"), now, &[])?;
    tx.execute("UPDATE earnings SET batch = NULL WHERE batch = ?", [batch])?;
    Ok(())
}
