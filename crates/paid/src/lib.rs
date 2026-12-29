//! Answers for tokens. A visitor of a shared worker gets a price and an exact
//! amount that nobody else gets, and sends it straight to the wallet of the
//! person who shares the worker. The transfer is seen on the chain, and the
//! visitor's key gets its answers. Nothing here holds money or a wallet key,
//! and nothing can be paid back from here.

use anyhow::{Context, Result, ensure};
use chain::{
    node::{Ask as Look, Node, Refused},
    value::{address, number, padded, pretty, shown, smallest, symbol, topic},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use share::{Ask, host::Door};
use std::{path::Path, time::Duration};

/// An offer is kept this long. A payment after that belongs to nobody.
const OFFER: i64 = 24 * 3600;
/// Open offers at the same time, so that strangers cannot fill the disk
const MOST_OFFERS: i64 = 10_000;
const WIDEST: u64 = 1_000_000;
const NARROWEST: u64 = 500;

const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS offers (
        token TEXT NOT NULL, amount TEXT NOT NULL, wallet TEXT NOT NULL, visitor TEXT NOT NULL,
        answers INTEGER NOT NULL CHECK (answers > 0), until INTEGER NOT NULL,
        PRIMARY KEY (token, wallet, amount)
    ) STRICT;
    CREATE TABLE IF NOT EXISTS payments (
        tx TEXT NOT NULL, place INTEGER NOT NULL, token TEXT NOT NULL, wallet TEXT NOT NULL,
        amount TEXT NOT NULL, payer TEXT NOT NULL, visitor TEXT, PRIMARY KEY (tx, place)
    ) STRICT;
    CREATE TABLE IF NOT EXISTS visitors (
        worker TEXT NOT NULL, visitor TEXT NOT NULL,
        left INTEGER NOT NULL CHECK (left >= 0), PRIMARY KEY (worker, visitor)
    ) STRICT;
    CREATE TABLE IF NOT EXISTS looked (
        token TEXT NOT NULL, wallet TEXT NOT NULL, block INTEGER NOT NULL, PRIMARY KEY (token, wallet)
    ) STRICT;";

/// What the owner decided
#[derive(Clone, Debug, PartialEq)]
pub struct Terms {
    /// Public key of the shared worker
    pub worker: String,
    /// Address of the token's contract. It has no default: a wrong one means
    /// answers for worthless coins.
    pub token: String,
    pub symbol: String,
    pub places: usize,
    /// Where the payments go
    pub wallet: String,
    /// Smallest units for `answers` answers
    pub price: u128,
    pub answers: i64,
}

impl Terms {
    /// Asks the contract for its name and form.
    pub fn new(
        node: &dyn Node,
        worker: &str,
        token: &str,
        wallet: &str,
        price: &str,
        answers: i64,
    ) -> Result<Self> {
        let (token, wallet) = (address(token)?, address(wallet)?);
        ensure!(
            token != wallet,
            "the wallet and the token are the same address"
        );
        ensure!(
            wallet.bytes().skip(2).any(|b| b != b'0'),
            "payments to this address would be lost"
        );
        ensure!(
            (1..=1000).contains(&answers),
            "sell 1 to 1000 answers at a time"
        );
        let code = node.ask(&Look::Code(&token))?;
        ensure!(
            code.as_str().is_some_and(|c| c.len() > 2),
            "there is no contract at the address of the token"
        );
        let read = |f: &str| node.ask(&Look::Read(&token, &topic(f)[..10]));
        let places = number(read("decimals()")?.as_str().unwrap_or(""))
            .context("this contract is not a token")? as usize;
        ensure!(
            (6..=30).contains(&places),
            "tokens with {places} places are not supported"
        );
        let symbol = symbol(read("symbol()")?.as_str().unwrap_or(""))
            .context("this token has no readable name")?;
        let price: u128 = smallest(price, places)?
            .parse()
            .context("this price is too high")?;
        ensure!(price > 0, "the price must be more than nothing");
        ensure!(price < u128::MAX / 4, "this price is too high");
        Ok(Self {
            worker: worker.into(),
            token,
            symbol,
            places,
            wallet,
            price,
            answers,
        })
    }

    pub fn amount(&self, units: u128) -> String {
        shown(&units.to_string(), self.places)
    }

    /// For the card of the worker
    pub fn line(&self) -> String {
        let what = match self.answers {
            1 => "an answer".to_string(),
            n => format!("{n} answers"),
        };
        format!("{} {} for {what}", self.amount(self.price), self.symbol)
    }
}

/// What the owner is told
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    Paid {
        amount: String,
        visitor: String,
    },
    /// Fits no offer: the wrong amount, too late, or something else entirely
    Unknown {
        amount: String,
        payer: String,
        tx: String,
    },
}

pub struct Books(Connection);

impl Books {
    pub fn open(file: &Path) -> Result<Self> {
        let db = Connection::open(file)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.execute_batch(TABLES)?;
        Ok(Self(db))
    }

    pub fn left(&self, worker: &str, visitor: &str) -> Result<i64> {
        let found = self.0.query_row(
            "SELECT left FROM visitors WHERE worker = ?1 AND visitor = ?2",
            [worker, visitor],
            |r| r.get(0),
        );
        Ok(found.optional()?.unwrap_or(0))
    }

    /// Takes one answer, if there is one.
    fn take(&self, worker: &str, visitor: &str) -> Result<bool> {
        let n = self.0.execute(
            "UPDATE visitors SET left = left - 1 WHERE worker = ?1 AND visitor = ?2 AND left > 0",
            [worker, visitor],
        )?;
        Ok(n == 1)
    }

    fn add(db: &Connection, worker: &str, visitor: &str, n: i64) -> Result<()> {
        db.execute(
            "INSERT INTO visitors VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET left = left + excluded.left",
            params![worker, visitor, n],
        )?;
        Ok(())
    }

    /// The exact amount this visitor should send. The same visitor gets the
    /// same offer until it ends or the terms change. `random` picks the last
    /// digits, which tell visitors apart.
    pub fn offer(&self, t: &Terms, visitor: &str, now: i64, random: u64) -> Result<u128> {
        self.0
            .execute("DELETE FROM offers WHERE until < ?1", [now])?;
        // The last digits come after nine places at most, so that every
        // wallet can send them.
        let digits = t.places.min(9);
        let unit = 10u128.pow((t.places - digits) as u32);
        let most = 10u64.pow(digits as u32 - 2) - 1;
        ensure!(
            t.price.is_multiple_of(unit * u128::from(most + 1)),
            "the price may have only two places after the point"
        );
        let who = self.id(t, visitor);
        let old: Option<String> = self
            .0
            .query_row(
                "SELECT amount FROM offers WHERE token = ?1 AND wallet = ?2 AND visitor = ?3
                 AND answers = ?4 AND until > ?5",
                params![t.token, t.wallet, who, t.answers, now + OFFER / 2],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(a) = old {
            let a: u128 = a.parse()?;
            if a > t.price && a - t.price <= u128::from(most) * unit {
                return Ok(a);
            }
        }
        let open: i64 = self
            .0
            .query_row("SELECT count(*) FROM offers", [], |r| r.get(0))?;
        ensure!(open < MOST_OFFERS, "too many open offers");
        for i in 0..50 {
            let last = (random.wrapping_add(i * 7919)) % most + 1;
            let amount = t.price + u128::from(last) * unit;
            let n = self.0.execute(
                "INSERT OR IGNORE INTO offers VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    t.token,
                    amount.to_string(),
                    t.wallet,
                    who,
                    t.answers,
                    now + OFFER
                ],
            )?;
            if n == 1 {
                return Ok(amount);
            }
        }
        anyhow::bail!("no free amount was found")
    }

    /// Worker and visitor in one word, because one wallet can serve several
    /// workers
    fn id(&self, t: &Terms, visitor: &str) -> String {
        format!("{}:{visitor}", t.worker)
    }

    /// Looks for payments up to `depth` blocks before the newest one.
    pub fn follow(
        &mut self,
        node: &dyn Node,
        t: &Terms,
        depth: u64,
        now: i64,
    ) -> Result<Vec<News>> {
        let whole = |v: &Value| -> Result<u64> {
            Ok(u64::try_from(number(v.as_str().context("no number")?)?)?)
        };
        let newest = whole(&node.ask(&Look::Block("latest"))?["number"])?;
        let end = newest.saturating_sub(depth);
        let seen: Option<i64> = self
            .0
            .query_row(
                "SELECT block FROM looked WHERE token = ?1 AND wallet = ?2",
                [&t.token, &t.wallet],
                |r| r.get(0),
            )
            .optional()?;
        let mut news = Vec::new();
        // Payments before the first look cannot be for us.
        let mut from = seen.map_or(end, |b| b as u64) + 1;
        if seen.is_none() {
            self.looked(t, end)?;
        }
        let mut width = WIDEST;
        let topics = json!([
            [topic("Transfer(address,address,uint256)")],
            null,
            [padded(&t.wallet)]
        ]);
        let contracts = [t.token.clone()];
        while from <= end {
            let to = end.min(from + width - 1);
            let ask = Look::Logs {
                from,
                to,
                contracts: Some(&contracts),
                topics: topics.clone(),
            };
            let found = match node.ask(&ask) {
                Err(e) if e.is::<Refused>() && width > NARROWEST => {
                    width = (width.min(to - from + 1) / 2).max(NARROWEST);
                    continue;
                }
                f => f?,
            };
            let tx = self.0.transaction()?;
            for l in found.as_array().context("the chain service gave no list")? {
                if let Some(n) = settle(&tx, t, l, now)? {
                    news.push(n);
                }
            }
            tx.execute(
                "INSERT INTO looked VALUES (?1, ?2, ?3)
                 ON CONFLICT DO UPDATE SET block = max(block, excluded.block)",
                params![t.token, t.wallet, to as i64],
            )?;
            tx.commit()?;
            from = to + 1;
        }
        Ok(news)
    }

    fn looked(&self, t: &Terms, block: u64) -> Result<()> {
        self.0.execute(
            "INSERT OR IGNORE INTO looked VALUES (?1, ?2, ?3)",
            params![t.token, t.wallet, block as i64],
        )?;
        Ok(())
    }
}

/// Counts one transfer, once.
fn settle(db: &Connection, t: &Terms, l: &Value, now: i64) -> Result<Option<News>> {
    let text = |v: &Value| v.as_str().unwrap_or("").to_lowercase();
    let topics = l["topics"].as_array().context("an event without topics")?;
    // The service could send something we did not ask for.
    let ours = topics.len() == 3
        && text(&l["address"]) == t.token
        && text(&topics[0]) == topic("Transfer(address,address,uint256)")
        && text(&topics[2]) == padded(&t.wallet)
        && l["removed"] != json!(true);
    if !ours {
        return Ok(None);
    }
    let units = number(&text(&l["data"])).context("an amount that is too large")?;
    if units == 0 {
        return Ok(None);
    }
    let (tx, place) = (text(&l["transactionHash"]), text(&l["logIndex"]));
    ensure!(tx.len() == 66, "a payment without its transaction");
    let place = i64::try_from(number(&place)?)?;
    let payer = chain::value::unpadded(&text(&topics[1]))?;
    let offer: Option<(String, i64)> = db
        .query_row(
            "SELECT visitor, answers FROM offers
             WHERE token = ?1 AND wallet = ?2 AND amount = ?3 AND until >= ?4",
            params![t.token, t.wallet, units.to_string(), now],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let new = db.execute(
        "INSERT OR IGNORE INTO payments VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            tx,
            place,
            t.token,
            t.wallet,
            units.to_string(),
            payer,
            offer.as_ref().map(|o| &o.0)
        ],
    )?;
    if new == 0 {
        return Ok(None);
    }
    let amount = t.amount(units);
    let Some((who, answers)) = offer else {
        return Ok(Some(News::Unknown { amount, payer, tx }));
    };
    let (worker, visitor) = who.split_once(':').context("a damaged offer")?;
    Books::add(db, worker, visitor, answers)?;
    // One offer is good for one payment.
    db.execute(
        "DELETE FROM offers WHERE token = ?1 AND wallet = ?2 AND amount = ?3",
        [&t.token, &t.wallet, &units.to_string()],
    )?;
    Ok(Some(News::Paid {
        amount,
        visitor: visitor.into(),
    }))
}

/// Lets in who has paid, and tells the others how to.
pub struct PaidDoor {
    pub books: Books,
    pub terms: Terms,
    /// Answers in an hour are limited for everybody, paid or not.
    pub open: share::host::Open,
    pub clock: fn() -> i64,
    pub random: fn() -> u64,
}

impl PaidDoor {
    fn how_to_pay(&self, visitor: &str) -> Result<String> {
        let t = &self.terms;
        let amount = self
            .books
            .offer(t, visitor, (self.clock)(), (self.random)())?;
        Ok(format!(
            "{}.\n\nSend exactly {} {} on Robinhood Chain to\n{}\n\nToken contract\n{}\n\n\
             The last digits show that it is you, so send this amount in one transfer, within \
             half a day. A few seconds later, ask again here, in the same browser. It goes \
             straight to the person who shares this AI, and cannot be taken back.",
            t.line(),
            t.amount(amount),
            t.symbol,
            pretty(&t.wallet),
            pretty(&t.token),
        ))
    }
}

impl Door for PaidDoor {
    fn enter(&mut self, visitor: &str, ask: &Ask) -> Result<(), String> {
        let broken = |_| "The payments cannot be read right now. Try again later.".to_string();
        let worker = &self.terms.worker;
        if self.books.left(worker, visitor).map_err(broken)? == 0 {
            return Err(self.how_to_pay(visitor).map_err(broken)?);
        }
        self.open.enter(visitor, ask)?;
        if !self.books.take(worker, visitor).map_err(broken)? {
            self.open.give_back(visitor, ask);
            return Err("This answer was already used.".into());
        }
        Ok(())
    }

    fn give_back(&mut self, visitor: &str, ask: &Ask) {
        self.open.give_back(visitor, ask);
        if let Err(e) = Books::add(&self.books.0, &self.terms.worker, visitor, 1) {
            eprintln!("visitor {visitor} did not get an answer back: {e:#}");
        }
    }
}

#[cfg(test)]
mod tests;
