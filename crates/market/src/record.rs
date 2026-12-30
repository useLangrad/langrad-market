//! A version in the public Registry on the chain. Its creator writes it there
//! with their own wallet; the market only looks whether it is true, and
//! remembers the transaction so that anybody can look too.

use crate::{Market, catalog::version, onchain::right_chain, pass::wallet_of, refuse};
use anyhow::{Context, Result, ensure};
use chain::{
    node::{Ask, Node},
    value::{number, topic, unpadded},
};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const MORE: &str = "ALTER TABLE versions ADD COLUMN onchain TEXT NOT NULL DEFAULT '';";

/// Selector of `agents(uint256)`, which begins with the creator
const AGENTS: &str = "0x513856c8";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Record {
    pub registry: String,
    /// The number of the worker in the Registry, and of this version of it
    pub agent: u64,
    pub n: u64,
    pub block: u64,
    pub tx: String,
}

pub(crate) fn read(text: &str) -> Option<Record> {
    serde_json::from_str(text).ok()
}

impl Market {
    pub fn wallet(&self, account: i64) -> Result<String> {
        wallet_of(&self.0, account)
    }

    /// Remembers the entry, if the chain says that this wallet made it for
    /// exactly this file in that transaction.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        node: &dyn Node,
        registry: &str,
        account: i64,
        id: i64,
        agent: u64,
        block: u64,
        tx: &str,
    ) -> Result<Record> {
        let v = version(&self.0, id)?;
        ensure!(v.creator == account, refuse("missing", "no such version"));
        ensure!(
            v.state == "active",
            refuse("conflict", "only a version on the market can be entered")
        );
        let (digest, had): (String, String) = self.0.query_row(
            "SELECT digest, onchain FROM versions WHERE id = ?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        ensure!(
            had.is_empty(),
            refuse("conflict", "this version is on the chain already")
        );
        let tx = tx.to_lowercase();
        ensure!(
            tx.len() == 66
                && tx.starts_with("0x")
                && tx[2..].bytes().all(|b| b.is_ascii_hexdigit()),
            refuse("invalid", "this is not a transaction")
        );
        let wallet = wallet_of(&self.0, account)?;
        right_chain(node, &self.policy()?)?;
        let word = format!("{agent:064x}");
        let made = node.ask(&Ask::Read(registry, &format!("{AGENTS}{word}")))?;
        let made = made.as_str().and_then(|m| m.get(..66));
        let creator = unpadded(made.context("the chain service gave no creator")?)?;
        ensure!(
            creator.eq_ignore_ascii_case(&wallet),
            refuse("denied", "this entry was made by another wallet")
        );
        let contracts = [registry.to_string()];
        let logs = node.ask(&Ask::Logs {
            from: block,
            to: block,
            contracts: Some(&contracts),
            topics: json!([
                topic("VersionAdded(uint256,uint256,bytes32)"),
                format!("0x{word}")
            ]),
        })?;
        let is = |v: &serde_json::Value, text: &str| {
            v.as_str()
                .is_some_and(|s| s.trim_start_matches("0x").eq_ignore_ascii_case(text))
        };
        let found = logs.as_array().into_iter().flatten().find(|l| {
            is(&l["transactionHash"], &tx[2..])
                && is(&l["data"], &digest)
                && l["address"]
                    .as_str()
                    .is_some_and(|a| a.eq_ignore_ascii_case(registry))
        });
        let Some(found) = found else {
            return Err(refuse(
                "denied",
                "the chain has no entry for this file in that transaction",
            )
            .into());
        };
        let record = Record {
            registry: registry.into(),
            agent,
            n: u64::try_from(number(found["topics"][2].as_str().unwrap_or_default())?)?,
            block,
            tx,
        };
        let text = serde_json::to_string(&record)?;
        self.change(|t| {
            let done = t.execute(
                "UPDATE versions SET onchain = ? WHERE id = ? AND onchain = ''",
                params![text, id],
            )?;
            ensure!(
                done == 1,
                refuse("conflict", "this version is on the chain already")
            );
            Ok(())
        })?;
        Ok(record)
    }
}
