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
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use share::{Ask, host::Door};
use std::{path::Path, time::Duration};

/// Places after the point that tell visitors apart; the price uses two others.
const LAST: u32 = 10;
const WIDEST: u64 = 1_000_000;
const NARROWEST: u64 = 500;

const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS secret (one INTEGER PRIMARY KEY CHECK (one = 1), bytes BLOB NOT NULL) STRICT;
    CREATE TABLE IF NOT EXISTS terms (
        worker TEXT NOT NULL, token TEXT NOT NULL, wallet TEXT NOT NULL, price TEXT NOT NULL,
        answers INTEGER NOT NULL CHECK (answers > 0), since INTEGER NOT NULL,
        PRIMARY KEY (worker, token, wallet, price)
    ) STRICT;
    CREATE TABLE IF NOT EXISTS payments (
        tx TEXT NOT NULL, place INTEGER NOT NULL, token TEXT NOT NULL, wallet TEXT NOT NULL,
        amount TEXT NOT NULL, payer TEXT NOT NULL, worker TEXT, visitor TEXT,
        PRIMARY KEY (tx, place)
    ) STRICT;
    CREATE INDEX IF NOT EXISTS open_payments ON payments (token, wallet, amount) WHERE visitor IS NULL;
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
            (LAST as usize + 2..=30).contains(&places),
            "a token needs 12 to 30 places after the point, and this one has {places}"
        );
        let symbol = symbol(read("symbol()")?.as_str().unwrap_or(""))
            .context("this token has no readable name")?;
        let price: u128 = smallest(price, places)?
            .parse()
            .context("this price is too high")?;
        ensure!(price > 0, "the price must be more than nothing");
        ensure!(price < u128::MAX / 4, "this price is too high");
        ensure!(
            price.is_multiple_of(10u128.pow(places as u32 - 2)),
            "the price may have only two places after the point"
        );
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

/// A transfer of the token to the owner's wallet. The visitor it belongs to
/// is known when that visitor asks again.
#[derive(Debug, Clone, PartialEq)]
pub struct Received {
    pub amount: String,
    pub payer: String,
    pub tx: String,
}

pub struct Books {
    db: Connection,
    secret: [u8; 32],
}

impl Books {
    pub fn open(file: &Path) -> Result<Self> {
        let db = Connection::open(file)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.execute_batch(TABLES)?;
        let mut new = [0; 32];
        getrandom::fill(&mut new).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
        // Made once. With another secret nobody would find an open payment.
        db.execute("INSERT OR IGNORE INTO secret VALUES (1, ?1)", [&new[..]])?;
        let secret = db.query_row("SELECT bytes FROM secret", [], |r| r.get(0))?;
        Ok(Self { db, secret })
    }

    pub fn left(&self, worker: &str, visitor: &str) -> Result<i64> {
        let found = self.db.query_row(
            "SELECT left FROM visitors WHERE worker = ?1 AND visitor = ?2",
            [worker, visitor],
            |r| r.get(0),
        );
        Ok(found.optional()?.unwrap_or(0))
    }

    /// Takes one answer, if there is one.
    fn take(&self, worker: &str, visitor: &str) -> Result<bool> {
        let n = self.db.execute(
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

    /// Remembers the terms, so that payments under older ones still count.
    pub fn agree(&self, t: &Terms, now: i64) -> Result<()> {
        self.db.execute(
            "INSERT INTO terms VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT DO UPDATE SET answers = excluded.answers, since = excluded.since",
            params![
                t.worker,
                t.token,
                t.wallet,
                t.price.to_string(),
                t.answers,
                now
            ],
        )?;
        Ok(())
    }

    /// The last digits of what this visitor sends. They follow from the
    /// visitor's key and a secret, so nothing is saved for people who only
    /// look, and nobody can work out the digits of somebody else.
    fn last(&self, t: &Terms, visitor: &str) -> u128 {
        let all = format!("{}\0{visitor}", t.worker);
        let digest = Sha256::new()
            .chain_update(self.secret)
            .chain_update(all)
            .finalize();
        let n = u64::from_be_bytes(digest[..8].try_into().expect("eight bytes"));
        let last = u128::from(n) % (10u128.pow(LAST) - 1) + 1;
        last * 10u128.pow(t.places as u32 - 2 - LAST)
    }

    /// The exact amount this visitor should send, always the same for the
    /// same price
    pub fn offer(&self, t: &Terms, visitor: &str) -> u128 {
        t.price + self.last(t, visitor)
    }

    /// Gives this visitor the answers of the payments that carry their last
    /// digits. Each payment is used once.
    pub fn claim(&mut self, t: &Terms, visitor: &str) -> Result<i64> {
        let last = self.last(t, visitor);
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let known: Vec<(String, i64)> = tx
            .prepare(
                "SELECT price, answers FROM terms WHERE worker = ?1 AND token = ?2 AND wallet = ?3",
            )?
            .query_map([&t.worker, &t.token, &t.wallet], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<Result<_, _>>()?;
        let mut sum = 0;
        for (price, answers) in known {
            let amount = price.parse::<u128>()? + last;
            let found = tx.execute(
                "UPDATE payments SET worker = ?1, visitor = ?2
                 WHERE token = ?3 AND wallet = ?4 AND amount = ?5 AND visitor IS NULL",
                params![t.worker, visitor, t.token, t.wallet, amount.to_string()],
            )?;
            sum += answers * found as i64;
        }
        if sum > 0 {
            Self::add(&tx, &t.worker, visitor, sum)?;
        }
        tx.commit()?;
        Ok(sum)
    }

    /// Looks for payments up to `depth` blocks before the newest one.
    pub fn follow(&mut self, node: &dyn Node, t: &Terms, depth: u64) -> Result<Vec<Received>> {
        let whole = |v: &Value| -> Result<u64> {
            Ok(u64::try_from(number(v.as_str().context("no number")?)?)?)
        };
        let newest = whole(&node.ask(&Look::Block("latest"))?["number"])?;
        let end = newest.saturating_sub(depth);
        let seen: Option<i64> = self
            .db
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
            let tx = self.db.transaction()?;
            for l in found.as_array().context("the chain service gave no list")? {
                if let Some(n) = settle(&tx, t, l)? {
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
        self.db.execute(
            "INSERT OR IGNORE INTO looked VALUES (?1, ?2, ?3)",
            params![t.token, t.wallet, block as i64],
        )?;
        Ok(())
    }
}

/// Writes down one transfer, once.
fn settle(db: &Connection, t: &Terms, l: &Value) -> Result<Option<Received>> {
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
    let new = db.execute(
        "INSERT OR IGNORE INTO payments VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL)",
        params![tx, place, t.token, t.wallet, units.to_string(), payer],
    )?;
    Ok((new == 1).then(|| Received {
        amount: t.amount(units),
        payer,
        tx,
    }))
}

/// Lets in who has paid, and tells the others how to.
pub struct PaidDoor {
    pub books: Books,
    pub terms: Terms,
    /// Answers in an hour are limited for everybody, paid or not.
    pub open: share::host::Open,
}

impl PaidDoor {
    fn how_to_pay(&self, visitor: &str) -> String {
        let t = &self.terms;
        let amount = self.books.offer(t, visitor);
        format!(
            "{}.\n\nSend exactly {} {} on Robinhood Chain to\n{}\n\nToken contract\n{}\n\n\
             The last digits show that it is you, so send this amount in one transfer. \
             Some seconds later, ask again here, in the same browser. It goes \
             straight to the person who shares this AI, and cannot be taken back.",
            t.line(),
            t.amount(amount),
            t.symbol,
            pretty(&t.wallet),
            pretty(&t.token),
        )
    }
}

impl Door for PaidDoor {
    fn enter(&mut self, visitor: &str, ask: &Ask) -> Result<(), String> {
        let broken = |_| "The payments cannot be read right now. Try again later.".to_string();
        let worker = &self.terms.worker;
        if self.books.left(worker, visitor).map_err(broken)? == 0
            && self.books.claim(&self.terms, visitor).map_err(broken)? == 0
        {
            return Err(self.how_to_pay(visitor));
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
        if let Err(e) = Books::add(&self.books.db, &self.terms.worker, visitor, 1) {
            eprintln!("visitor {visitor} did not get an answer back: {e:#}");
        }
    }
}

#[cfg(test)]
mod tests;
