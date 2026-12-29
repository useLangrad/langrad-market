//! Sign in with a wallet, and what holding the token includes each day.
//! Nothing is sent, approved or locked.

use crate::{Market, Policy, Refused, ledger, ledger::usd, policy, random, refuse};
use anyhow::{Context, Result, ensure};
use k256::ecdsa::{RecoveryId, Signature, VerifyingKey};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use sha3::{Digest, Keccak256};

pub const DAY: i64 = 86_400;
const SIGN_IN: i64 = 300;

pub const TABLES: &str = "
    CREATE TABLE challenges (
        nonce TEXT PRIMARY KEY, wallet TEXT NOT NULL, message TEXT NOT NULL,
        until INTEGER NOT NULL, used INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    CREATE TABLE accounts (
        id INTEGER PRIMARY KEY, wallet TEXT NOT NULL UNIQUE, created INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE grants (
        id INTEGER PRIMARY KEY, account INTEGER NOT NULL REFERENCES accounts,
        day INTEGER NOT NULL, policy INTEGER NOT NULL REFERENCES policies,
        level TEXT NOT NULL, units INTEGER NOT NULL, unit INTEGER NOT NULL,
        block INTEGER NOT NULL, closed INTEGER NOT NULL DEFAULT 0, UNIQUE (account, day)
    ) STRICT;";

/// What a wallet held, in billionths of a token, read from the chain by the
/// caller. The balance at 00:00 UTC counts, so that one token moved between
/// many wallets during a day is counted once.
#[derive(Debug, Clone)]
pub struct Held {
    pub chain: u64,
    pub token: String,
    pub at_midnight: i64,
    pub now: i64,
    pub block: u64,
    pub seen: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Pass {
    pub level: String,
    pub units: i64,
    pub left: i64,
    pub reserved: i64,
    pub used: i64,
    /// When unused units end
    pub until: i64,
    /// Bought credits, in millionths of a dollar. These do not end.
    pub bought: i64,
}

/// What a balance is good for. Looking at it gives nothing and moves nothing.
#[derive(Debug, Serialize, PartialEq)]
pub struct Standing {
    /// In billionths of a token, now
    pub holds: i64,
    /// Counts today: held at 00:00 UTC and still now
    pub today: Option<crate::Level>,
    /// Counts from the next 00:00 UTC if nothing is moved until then
    pub tomorrow: Option<crate::Level>,
    /// The next level up from what is held now
    pub next: Option<crate::Level>,
}

fn date(seconds: i64) -> String {
    // Days to a calendar date, after Howard Hinnant's civil_from_days
    let z = seconds.div_euclid(DAY) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, (mp + 2) % 12 + 1);
    let y = yoe + era * 400 + i64::from(m <= 2);
    let s = seconds.rem_euclid(DAY);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// The address whose key signed this text (EIP-191)
pub fn signer(message: &str, signature: &str) -> Result<String> {
    let bad = || refuse("denied", "this signature is not valid");
    let digits = signature.trim_start_matches("0x");
    ensure!(digits.len() == 130 && digits.is_ascii(), bad());
    let bytes = (0..65)
        .map(|i| u8::from_str_radix(&digits[2 * i..2 * i + 2], 16))
        .collect::<Result<Vec<u8>, _>>()
        .map_err(|_| bad())?;
    let signed = Signature::from_slice(&bytes[..64]).map_err(|_| bad())?;
    // The other form of the same signature is not accepted (EIP-2).
    ensure!(signed.normalize_s().is_none(), bad());
    let id = bytes[64]
        .checked_sub(27)
        .filter(|v| *v < 2)
        .and_then(RecoveryId::from_byte)
        .ok_or_else(bad)?;
    let hash = Keccak256::digest(format!(
        "\x19Ethereum Signed Message:\n{}{message}",
        message.len()
    ));
    let key = VerifyingKey::recover_from_prehash(&hash, &signed, id).map_err(|_| bad())?;
    Ok(address_of(&key))
}

pub(crate) fn address_of(key: &VerifyingKey) -> String {
    let hash = Keccak256::digest(&key.to_encoded_point(false).as_bytes()[1..]);
    let digits: String = hash[12..].iter().map(|b| format!("{b:02x}")).collect();
    format!("0x{digits}")
}

pub(crate) fn wallet_of(db: &Connection, account: i64) -> Result<String> {
    db.query_row("SELECT wallet FROM accounts WHERE id = ?", [account], |r| {
        r.get(0)
    })
    .optional()?
    .ok_or_else(|| refuse("missing", "no such account").into())
}

fn level<'a>(p: &'a Policy, held: &Held) -> Option<&'a crate::Level> {
    reached(p, held.at_midnight.min(held.now))
}

fn reached(p: &Policy, balance: i64) -> Option<&crate::Level> {
    p.levels.iter().rev().find(|l| balance >= l.from)
}

/// The open grant of today and what is left in it
pub(crate) fn today(db: &Connection, account: i64, now: i64) -> Result<Option<(i64, i64, i64)>> {
    let found = db
        .query_row(
            "SELECT id, unit FROM grants WHERE account = ? AND day = ? AND closed = 0",
            [account, now.div_euclid(DAY)],
            |r| Ok((r.get::<_, i64>(0)?, r.get(1)?)),
        )
        .optional()?;
    found
        .map(|(id, unit)| {
            Ok((
                id,
                unit,
                ledger::balance(db, &format!("grant:{id}"), ledger::USD)?,
            ))
        })
        .transpose()
}

impl Market {
    /// The text a wallet shows and signs. It works once, for five minutes.
    pub fn challenge(&mut self, wallet: &str, now: i64) -> Result<String> {
        let wallet = chain::value::address(wallet)?;
        let nonce = random("")?;
        self.change(|tx| {
            let p = policy(tx)?.1;
            let message = format!(
                "{} wants you to sign in with your Ethereum account:\n{}\n\n\
                 Sign in to Langrad. This moves nothing and allows no payment.\n\n\
                 URI: https://{}\nVersion: 1\nChain ID: {}\nNonce: {nonce}\nIssued At: {}\nExpiration Time: {}",
                p.site,
                chain::value::pretty(&wallet),
                p.site,
                p.chain,
                date(now),
                date(now + SIGN_IN)
            );
            tx.execute("DELETE FROM challenges WHERE until < ?", [now - DAY])?;
            tx.execute(
                "INSERT INTO challenges (nonce, wallet, message, until) VALUES (?, ?, ?, ?)",
                params![nonce, wallet, message, now + SIGN_IN],
            )?;
            Ok(message)
        })
    }

    /// The account of the wallet that signed, new if it is the first time
    pub fn sign_in(&mut self, message: &str, signature: &str, now: i64) -> Result<i64> {
        let by = signer(message, signature)?;
        self.change(|tx| {
            let done = tx.execute(
                "UPDATE challenges SET used = 1
                 WHERE message = ? AND wallet = ? AND used = 0 AND until >= ?",
                params![message, by, now],
            )?;
            ensure!(
                done == 1,
                refuse(
                    "denied",
                    "this sign-in was already used, is too old, or is not ours"
                )
            );
            tx.execute(
                "INSERT OR IGNORE INTO accounts (wallet, created) VALUES (?, ?)",
                params![by, now],
            )?;
            Ok(
                tx.query_row("SELECT id FROM accounts WHERE wallet = ?", [by], |r| {
                    r.get(0)
                })?,
            )
        })
    }

    /// Put today's units on the account, as far as the fund can cover all of
    /// them. Asking again gives nothing twice; a higher level adds the
    /// difference.
    pub fn claim(&mut self, account: i64, held: &Held, now: i64) -> Result<Pass> {
        self.change(|tx| {
            close_old(tx, now)?;
            let (version, p) = policy(tx)?;
            crate::there(&p.token)?;
            ensure!(
                held.chain == p.chain
                    && chain::value::address(&held.token)? == chain::value::address(&p.token)?,
                refuse("denied", "this is another chain or another token")
            );
            ensure!(
                held.seen <= now && now - held.seen <= p.fresh,
                refuse("stale", "the balance was read too long ago")
            );
            wallet_of(tx, account)?;
            let day = now.div_euclid(DAY);
            let old: Option<(i64, i64, i64)> = tx
                .query_row(
                    "SELECT id, units, unit FROM grants WHERE account = ? AND day = ?",
                    [account, day],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            if let Some(l) = level(&p, held) {
                let (id, had, unit) = match old {
                    Some(x) => x,
                    None => {
                        tx.execute(
                            "INSERT INTO grants (account, day, policy, level, units, unit, block)
                             VALUES (?, ?, ?, ?, 0, ?, ?)",
                            params![account, day, version, l.name, p.unit, held.block as i64],
                        )?;
                        (tx.last_insert_rowid(), 0, p.unit)
                    }
                };
                if l.daily_units > had {
                    let cost = (l.daily_units - had)
                        .checked_mul(unit)
                        .context("a grant is out of range")?;
                    let key = format!("grant:{id}:{}", l.daily_units);
                    ledger::post(
                        tx,
                        &key,
                        "daily units",
                        now,
                        &[usd("fund", &format!("grant:{id}"), cost)],
                    )
                    .map_err(|e| match e.downcast::<Refused>() {
                        Ok(r) if r.code == "limit" => refuse(
                            "limit",
                            "the fund cannot cover more free units today. Nothing was charged",
                        )
                        .into(),
                        Ok(r) => r.into(),
                        Err(e) => e,
                    })?;
                    tx.execute(
                        "UPDATE grants SET units = ?, level = ?, block = ? WHERE id = ?",
                        params![l.daily_units, l.name, held.block as i64, id],
                    )?;
                }
            }
            see(tx, account, now)
        })
    }

    /// The level of a balance, without claiming anything for it.
    pub fn standing(&self, held: &Held) -> Result<Standing> {
        let p = self.policy()?;
        Ok(Standing {
            holds: held.now,
            today: level(&p, held).cloned(),
            tomorrow: reached(&p, held.now).cloned(),
            next: p.levels.iter().find(|l| held.now < l.from).cloned(),
        })
    }

    pub fn pass(&self, account: i64, now: i64) -> Result<Pass> {
        see(&self.0, account, now)
    }

    /// Give what was not used on earlier days back to the fund
    pub fn close_days(&mut self, now: i64) -> Result<()> {
        self.change(|tx| close_old(tx, now))
    }
}

fn close_old(db: &Connection, now: i64) -> Result<()> {
    crate::usage::free_shares(db, now)?;
    let old = db
        .prepare("SELECT id FROM grants WHERE closed = 0 AND day < ?")?
        .query_map([now.div_euclid(DAY)], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    for id in old {
        let from = format!("grant:{id}");
        let left = ledger::balance(db, &from, ledger::USD)?;
        ledger::post(
            db,
            &format!("close:{id}"),
            "day ended",
            now,
            &[usd(&from, "fund", left)],
        )?;
        db.execute("UPDATE grants SET closed = 1 WHERE id = ?", [id])?;
    }
    Ok(())
}

fn see(db: &Connection, account: i64, now: i64) -> Result<Pass> {
    wallet_of(db, account)?;
    let day = now.div_euclid(DAY);
    let bought = ledger::balance(db, &format!("bought:{account}"), ledger::USD)?;
    let mut out = Pass {
        level: "Free".into(),
        units: 0,
        left: 0,
        reserved: 0,
        used: 0,
        until: (day + 1) * DAY,
        bought,
    };
    let row = db
        .query_row(
            "SELECT id, level, units, unit FROM grants WHERE account = ? AND day = ? AND closed = 0",
            [account, day],
            |r| Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)?)),
        )
        .optional()?;
    if let Some((id, level, units, unit)) = row {
        out.level = level;
        out.units = units;
        out.left = ledger::balance(db, &format!("grant:{id}"), ledger::USD)? / unit;
        out.reserved = db.query_row(
            "SELECT coalesce(sum(sponsored), 0) FROM requests WHERE grant_ = ? AND state = 'reserved'",
            [id],
            |r| r.get(0),
        )?;
        out.used = units - out.left - out.reserved;
    }
    Ok(out)
}

#[cfg(test)]
#[test]
fn dates() {
    assert_eq!(date(0), "1970-01-01T00:00:00Z");
    assert_eq!(date(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(date(1_798_502_399), "2026-12-28T23:59:59Z");
}
