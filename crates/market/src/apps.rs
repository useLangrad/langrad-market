//! Langrad on somebody's computer, connected to their account. The program
//! shows a code, the person allows it on the page where they are signed in,
//! and the program gets a secret of its own. It can hand in and fetch workers,
//! and never spends money.

use crate::{Market, pass::DAY, random, refuse};
use anyhow::{Result, ensure};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};

pub const TABLES: &str = "
    CREATE TABLE links (
        code TEXT PRIMARY KEY, secret TEXT NOT NULL UNIQUE, name TEXT NOT NULL,
        until INTEGER NOT NULL, account INTEGER REFERENCES accounts
    ) STRICT;
    CREATE TABLE apps (
        id INTEGER PRIMARY KEY, account INTEGER NOT NULL REFERENCES accounts,
        secret TEXT NOT NULL UNIQUE, name TEXT NOT NULL, created INTEGER NOT NULL
    ) STRICT;";

/// Seconds a code can be allowed
const WAIT: i64 = 600;
/// After this a computer must be connected again.
const LASTS: i64 = 365 * DAY;
/// No letters that look alike
const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

#[derive(Debug, Serialize, PartialEq)]
pub struct App {
    pub id: i64,
    pub name: String,
    pub created: i64,
}

#[derive(Debug, Serialize)]
pub struct Link {
    /// Shown on both sides, such as `ABCD-EFGH`
    pub code: String,
    /// Only for the program that asked
    pub secret: String,
    pub seconds: i64,
}

/// Only this is kept, so that the books alone open nothing.
fn mark(secret: &str) -> String {
    format!("{:x}", Sha256::digest(secret))
}

fn new_code() -> Result<String> {
    let mut b = [0; 8];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    let all: String = b
        .iter()
        .map(|x| LETTERS[usize::from(x % 32)] as char)
        .collect();
    Ok(format!("{}-{}", &all[..4], &all[4..]))
}

impl Market {
    pub fn start_link(&mut self, name: &str, now: i64) -> Result<Link> {
        let name: String = name
            .chars()
            .filter(|c| !c.is_control())
            .take(60)
            .collect::<String>()
            .trim()
            .into();
        ensure!(
            !name.is_empty(),
            refuse("invalid", "the computer needs a name")
        );
        let (code, secret) = (new_code()?, random("link-")?);
        self.change(|tx| {
            tx.execute("DELETE FROM links WHERE until <= ?", [now])?;
            tx.execute(
                "INSERT INTO links (code, secret, name, until) VALUES (?, ?, ?, ?)",
                params![code, mark(&secret), name, now + WAIT],
            )?;
            Ok(())
        })?;
        Ok(Link {
            code,
            secret,
            seconds: WAIT,
        })
    }

    /// The name of the computer that waits with this code
    pub fn link(&self, code: &str, now: i64) -> Result<String> {
        self.0
            .query_row(
                "SELECT name FROM links WHERE code = ? AND until > ? AND account IS NULL",
                params![code, now],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| refuse("missing", "this code is not known or too old").into())
    }

    pub fn allow_link(&mut self, account: i64, code: &str, now: i64) -> Result<()> {
        self.change(|tx| {
            let done = tx.execute(
                "UPDATE links SET account = ? WHERE code = ? AND until > ? AND account IS NULL",
                params![account, code, now],
            )?;
            ensure!(
                done == 1,
                refuse("missing", "this code is not known or too old")
            );
            Ok(())
        })
    }

    /// The program's own secret, once, after the person said yes. `None` means
    /// not yet.
    pub fn finish_link(&mut self, secret: &str, now: i64) -> Result<Option<String>> {
        let own = random("app-")?;
        self.change(|tx| {
            let (name, account): (String, Option<i64>) = tx
                .query_row(
                    "SELECT name, account FROM links WHERE secret = ? AND until > ?",
                    params![mark(secret), now],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .ok_or_else(|| refuse("ended", "nobody allowed it in time. Start again"))?;
            let Some(account) = account else {
                return Ok(None);
            };
            tx.execute("DELETE FROM links WHERE secret = ?", [mark(secret)])?;
            tx.execute(
                "INSERT INTO apps (account, secret, name, created) VALUES (?, ?, ?, ?)",
                params![account, mark(&own), name, now],
            )?;
            Ok(Some(own))
        })
    }

    pub fn app_account(&self, secret: &str, now: i64) -> Result<i64> {
        self.0
            .query_row(
                "SELECT account FROM apps WHERE secret = ? AND created > ?",
                params![mark(secret), now - LASTS],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| refuse("sign-in", "this computer is not connected any more").into())
    }

    pub fn apps(&self, account: i64) -> Result<Vec<App>> {
        let mut q = self
            .0
            .prepare("SELECT id, name, created FROM apps WHERE account = ? ORDER BY id DESC")?;
        let rows = q.query_map([account], |r| {
            Ok(App {
                id: r.get(0)?,
                name: r.get(1)?,
                created: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn remove_app(&mut self, account: i64, id: i64) -> Result<()> {
        self.change(|tx| {
            let done = tx.execute(
                "DELETE FROM apps WHERE id = ? AND account = ?",
                [id, account],
            )?;
            ensure!(done == 1, refuse("missing", "no such computer"));
            Ok(())
        })
    }

    /// The program itself says goodbye.
    pub fn leave_app(&mut self, secret: &str) -> Result<()> {
        self.change(|tx| {
            tx.execute("DELETE FROM apps WHERE secret = ?", [mark(secret)])?;
            Ok(())
        })
    }
}
