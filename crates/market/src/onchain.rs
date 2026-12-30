//! What the market reads from the chain, and the calls that people sign with
//! their own wallets. Nothing here signs or sends.

use crate::{
    Market, Policy,
    ledger::{self, TOKEN},
    pass::{DAY, Held, wallet_of},
    pay::{Outcome, Quote, SMALLEST, Seen},
    policy, refuse, there,
};
use anyhow::{Context, Result, ensure};
use chain::{
    node::{Ask, Node},
    value::{decimal, number, padded, topic, unpadded},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;

/// Blocks asked for at once; every service allows this many.
const WIDTH: u64 = 10_000;

pub const TABLES: &str = "
    CREATE TABLE reading (chain INTEGER NOT NULL, contract TEXT NOT NULL, next INTEGER NOT NULL,
        PRIMARY KEY (chain, contract)) STRICT;
    CREATE TABLE midnights (chain INTEGER NOT NULL, day INTEGER NOT NULL, block INTEGER NOT NULL,
        PRIMARY KEY (chain, day)) STRICT;";

/// One call for a wallet to sign
#[derive(Debug, Serialize, PartialEq)]
pub struct Call {
    pub what: String,
    pub chain: u64,
    pub to: String,
    pub data: String,
}

#[derive(Debug, Default)]
pub struct News {
    pub credited: usize,
    pub problems: Vec<String>,
    pub paid_out: Vec<i64>,
    pub cancelled: Vec<i64>,
}

fn word(n: u128) -> String {
    format!("{n:064x}")
}

fn bytes(hex: &str) -> Vec<u8> {
    let d = hex.trim_start_matches("0x");
    (0..d.len() / 2)
        .filter_map(|i| u8::from_str_radix(&d[2 * i..2 * i + 2], 16).ok())
        .collect()
}

/// Keccak of bytes written as hexadecimal digits
fn hash(hex: &str) -> String {
    use sha3::Digest;
    let h = sha3::Keccak256::digest(bytes(hex));
    format!(
        "0x{}",
        h.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )
}

fn call(signature: &str, rest: &str) -> String {
    format!("{}{rest}", &topic(signature)[..10])
}

fn field<'a>(v: &'a Value, name: &str) -> Result<&'a str> {
    v[name]
        .as_str()
        .with_context(|| format!("the chain service left out {name}"))
}

/// Number and time of a block
fn block(node: &dyn Node, tag: &str) -> Result<(u64, i64)> {
    let b = node.ask(&Ask::Block(tag))?;
    Ok((
        number(field(&b, "number")?)? as u64,
        number(field(&b, "timestamp")?)? as i64,
    ))
}

pub(crate) fn right_chain(node: &dyn Node, p: &Policy) -> Result<()> {
    let n = node.ask(&Ask::ChainNumber)?;
    ensure!(
        number(n.as_str().unwrap_or("0x0"))? == u128::from(p.chain),
        refuse("denied", "the chain service answers for another chain")
    );
    Ok(())
}

fn read(node: &dyn Node, to: &str, data: &str, at: u64) -> Result<String> {
    let at = format!("0x{at:x}");
    let v = node.ask(&Ask::ReadAt(to, data, &at))?;
    let text = v.as_str().context("the chain service gave no text")?;
    ensure!(text.len() == 66, "a contract gave an unexpected answer");
    Ok(text.to_string())
}

/// Whole billionths of a token; a smaller rest does not count.
fn tokens(word: &str) -> Result<i64> {
    let whole: u128 = decimal(word)?.parse().unwrap_or(u128::MAX);
    Ok(i64::try_from(whole / SMALLEST).unwrap_or(i64::MAX))
}

/// The last block that is not later than `time`
fn block_before(node: &dyn Node, time: i64, last: u64) -> Result<u64> {
    let (mut a, mut b) = (0, last);
    while a < b {
        let middle = a + (b - a).div_ceil(2);
        if block(node, &format!("0x{middle:x}"))?.1 <= time {
            a = middle;
        } else {
            b = middle - 1;
        }
    }
    ensure!(
        block(node, &format!("0x{a:x}"))?.1 <= time,
        "the chain is younger than this day"
    );
    Ok(a)
}

/// The number a payout has on the chain. It is the same every time.
fn payout_number(p: &Policy, batch: i64) -> String {
    let text = format!("Langrad payout {batch} of {} on {}", p.site, p.chain);
    topic(&text)
}

impl Market {
    /// Do the contracts fit together? Ask before using new rules.
    pub fn check_contracts(&self, node: &dyn Node) -> Result<()> {
        Self::check_rules(&self.policy()?, node)
    }

    /// The same for rules that are not used yet
    pub fn check_rules(p: &Policy, node: &dyn Node) -> Result<()> {
        right_chain(node, p)?;
        let last = block(node, "latest")?.0;
        there(&p.token)?;
        for contract in [&p.checkout, &p.payouts]
            .into_iter()
            .filter(|c| !c.is_empty())
        {
            let token = unpadded(&read(node, contract, &call("token()", ""), last)?)?;
            ensure!(
                token.eq_ignore_ascii_case(&p.token),
                "{contract} works with another token"
            );
        }
        ensure!(
            number(&read(node, &p.token, &call("decimals()", ""), last)?)? == 18,
            "the token must have 18 places after the point"
        );
        Ok(())
    }

    /// Read what the wallet of an account held at 00:00 UTC and holds now.
    /// Only final blocks count, so shortly after midnight this has to wait.
    pub fn held(&mut self, node: &dyn Node, account: i64, now: i64) -> Result<Held> {
        let p = self.policy()?;
        there(&p.token)?;
        let wallet = wallet_of(&self.0, account)?;
        right_chain(node, &p)?;
        let day = now.div_euclid(DAY);
        let (last, time) = block(node, "finalized")?;
        ensure!(
            time >= day * DAY,
            refuse(
                "wait",
                "the chain needs some minutes after midnight. Try again soon"
            )
        );
        let known: Option<i64> = self
            .0
            .query_row(
                "SELECT block FROM midnights WHERE chain = ? AND day = ?",
                [p.chain as i64, day],
                |r| r.get(0),
            )
            .optional()?;
        let midnight = match known {
            Some(b) => b as u64,
            None => {
                let b = block_before(node, day * DAY, last)?;
                self.0.execute(
                    "INSERT OR IGNORE INTO midnights VALUES (?, ?, ?)",
                    [p.chain as i64, day, b as i64],
                )?;
                b
            }
        };
        let ask = call(
            "balanceOf(address)",
            padded(&wallet).trim_start_matches("0x"),
        );
        Ok(Held {
            chain: p.chain,
            token: p.token.clone(),
            at_midnight: tokens(&read(node, &p.token, &ask, midnight)?)?,
            now: tokens(&read(node, &p.token, &ask, last)?)?,
            block: last,
            seen: now,
        })
    }

    /// Read new final payments and payouts. After a stop it goes on where it
    /// was; reading something twice changes nothing.
    pub fn follow(&mut self, node: &dyn Node, start: u64, now: i64) -> Result<News> {
        let p = self.policy()?;
        right_chain(node, &p)?;
        let last = block(node, "finalized")?.0;
        let mut news = News::default();
        let mut times: HashMap<u64, i64> = HashMap::new();
        there(&p.token)?;
        for contract in [p.checkout.to_lowercase(), p.payouts.to_lowercase()]
            .into_iter()
            .filter(|c| !c.is_empty())
        {
            let next: Option<i64> = self
                .0
                .query_row(
                    "SELECT next FROM reading WHERE chain = ? AND contract = ?",
                    params![p.chain as i64, contract],
                    |r| r.get(0),
                )
                .optional()?;
            let mut from = next.map_or(start, |n| n as u64);
            while from <= last {
                let to = last.min(from + WIDTH - 1);
                let list = [contract.clone()];
                let logs = node.ask(&Ask::Logs {
                    from,
                    to,
                    contracts: Some(&list),
                    topics: json!([]),
                })?;
                for log in logs.as_array().context("the chain service gave no list")? {
                    ensure!(
                        field(log, "address")?.eq_ignore_ascii_case(&contract),
                        "the chain service answered for another contract"
                    );
                    let at = number(field(log, "blockNumber")?)? as u64;
                    ensure!(
                        (from..=to).contains(&at),
                        "the chain service answered for other blocks"
                    );
                    self.event(&p, log, at, node, &mut times, now, &mut news)?;
                }
                from = to + 1;
                self.0.execute(
                    "INSERT INTO reading VALUES (?1, ?2, ?3) ON CONFLICT DO UPDATE SET next = ?3",
                    params![p.chain as i64, contract, from as i64],
                )?;
            }
        }
        Ok(news)
    }

    #[allow(clippy::too_many_arguments)]
    fn event(
        &mut self,
        p: &Policy,
        log: &Value,
        at: u64,
        node: &dyn Node,
        times: &mut HashMap<u64, i64>,
        now: i64,
        news: &mut News,
    ) -> Result<()> {
        let topics: Vec<&str> = log["topics"]
            .as_array()
            .map(|t| t.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let data = field(log, "data")?.trim_start_matches("0x");
        let tx = field(log, "transactionHash")?;
        let is = |event: &str| topics.first().is_some_and(|t| *t == topic(event));
        let part = |i: usize| {
            data.get(64 * i..64 * (i + 1))
                .context("an event is cut off")
        };
        if is("Paid(bytes32,address,uint256,uint256)") {
            ensure!(topics.len() == 3, "an event is cut off");
            let time = match times.get(&at) {
                Some(t) => *t,
                None => {
                    let t = block(node, &format!("0x{at:x}"))?.1;
                    times.insert(at, t);
                    t
                }
            };
            let seen = Seen {
                chain: p.chain,
                contract: p.checkout.clone(),
                token: p.token.clone(),
                tx: tx.into(),
                place: number(field(log, "logIndex")?)? as u64,
                order: topics[1].into(),
                payer: unpadded(topics[2])?,
                // More than any supply; it will not fit a quote.
                amount: decimal(part(0)?)?.parse().unwrap_or(u128::MAX),
                at: time,
                last: true,
            };
            match self.payment(&seen, now)? {
                Outcome::Credited { .. } => news.credited += 1,
                Outcome::Problem(why) => news.problems.push(format!("{why}: {tx}")),
            }
        } else if is("BatchExecuted(bytes32,uint256,uint256)")
            || is("BatchCancelled(bytes32,address)")
        {
            ensure!(topics.len() >= 2, "an event is cut off");
            let Some(batch) = batch_of(&self.0, topics[1])? else {
                news.problems.push(format!("a payout we do not know: {tx}"));
                return Ok(());
            };
            if is("BatchCancelled(bytes32,address)") {
                self.payout_stopped(batch, now)?;
                news.cancelled.push(batch);
            } else {
                let total = tokens(part(0)?)?;
                self.payout_done(batch, tx, total, now)?;
                news.paid_out.push(batch);
            }
        }
        Ok(())
    }

    /// What the buyer signs for a quote: first the permission for exactly this
    /// amount, then the payment.
    pub fn payment_calls(&self, q: &Quote) -> Result<Vec<Call>> {
        let p = self.policy()?;
        let checkout = there(&p.checkout)?;
        let amount = word(q.tokens as u128 * SMALLEST);
        let order = q.id.trim_start_matches("0x");
        let call = |what: &str, to: &str, data| Call {
            what: what.into(),
            chain: p.chain,
            to: to.into(),
            data,
        };
        let spender = padded(checkout);
        let allow = [spender.trim_start_matches("0x"), &amount].concat();
        let pay = [order, &amount, &word(q.until as u128)].concat();
        Ok(vec![
            call(
                "allow",
                &p.token,
                self::call("approve(address,uint256)", &allow),
            ),
            call(
                "pay",
                checkout,
                self::call("pay(bytes32,uint256,uint256)", &pay),
            ),
        ])
    }

    /// The three calls of an approved payout: the proposer signs the first,
    /// the approver the second, anyone the third. From here on only the chain
    /// can say that it was paid or cancelled. Asking again gives the same.
    pub fn payout_calls(&mut self, batch: i64) -> Result<Vec<Call>> {
        let lines = self.payout_lines(batch)?;
        self.change(|tx| {
            let p = policy(tx)?.1;
            there(&p.payouts)?;
            let number = payout_number(&p, batch);
            let (state, known): (String, Option<String>) = tx
                .query_row(
                    "SELECT state, number FROM batches WHERE id = ?",
                    [batch],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .ok_or_else(|| refuse("missing", "no such payout"))?;
            ensure!(
                state == "approved" || state == "submitted",
                refuse("conflict", "this payout is not approved, or it is finished")
            );
            ensure!(
                known.is_none_or(|k| k == number),
                refuse(
                    "conflict",
                    "the rules changed after this payout was sent. Cancel it on the chain"
                )
            );
            tx.execute(
                "UPDATE batches SET state = 'submitted', number = ? WHERE id = ?",
                params![number, batch],
            )?;
            let id = number.trim_start_matches("0x");
            let n = lines.len() as u128;
            let mut list = word(n);
            for l in &lines {
                list += padded(&l.wallet).trim_start_matches("0x");
            }
            list += &word(n);
            for l in &lines {
                list += &word(l.tokens as u128 * SMALLEST);
            }
            let place = |first: u128| word(first) + &word(first + 32 * (1 + n));
            let me = padded(&p.payouts);
            let all = hash(
                &[
                    &word(p.chain.into()),
                    me.trim_start_matches("0x"),
                    id,
                    &place(160),
                    &list,
                ]
                .concat(),
            );
            let two = format!("{id}{}", all.trim_start_matches("0x"));
            Ok([
                ("propose", call("propose(bytes32,bytes32)", &two)),
                ("approve", call("approve(bytes32,bytes32)", &two)),
                (
                    "execute",
                    call(
                        "execute(bytes32,address[],uint256[])",
                        &[id, &place(96), &list].concat(),
                    ),
                ),
            ]
            .into_iter()
            .map(|(what, data)| Call {
                what: what.into(),
                chain: p.chain,
                to: p.payouts.clone(),
                data,
            })
            .collect())
        })
    }

    /// Compare the tokens in our books with those on the chain
    pub fn compare_treasury(&self, node: &dyn Node, treasury: &str) -> Result<(i64, i64)> {
        let p = self.policy()?;
        let last = block(node, "finalized")?.0;
        let ask = |who: &str| call("balanceOf(address)", padded(who).trim_start_matches("0x"));
        let there = tokens(&read(node, &p.token, &ask(treasury), last)?)?
            + tokens(&read(node, &p.token, &ask(&p.payouts), last)?)?;
        let ours: i64 = self.0.query_row(
            "SELECT coalesce(sum(amount), 0) FROM balances WHERE asset = ? AND account <> ?",
            [TOKEN, ledger::OUTSIDE],
            |r| r.get(0),
        )?;
        Ok((ours, there))
    }
}

fn batch_of(db: &Connection, number: &str) -> Result<Option<i64>> {
    Ok(db
        .query_row(
            "SELECT id FROM batches WHERE number = ?",
            [number.to_lowercase()],
            |r| r.get(0),
        )
        .optional()?)
}
