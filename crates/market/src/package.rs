//! What belongs to a version beside its file: the model it was trained on, so
//! that a buyer can get the same one, and what tests said.

use crate::refuse;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Where a buyer can fetch a base model. Everything there is pinned by digest,
/// but a program should not be sent to any address a stranger wrote down.
const PLACES: [&str; 2] = ["https://huggingface.co/", "https://langrad.com/"];
/// Langrad's own small model, which is inside the program
const INSIDE: (&str, &str) = ("built-in", "langrad-tiny");
const LONGEST: usize = 48 << 10;

#[derive(Debug, Deserialize)]
struct Base {
    name: String,
    license: String,
    source: String,
    files: Vec<BaseFile>,
}

#[derive(Debug, Deserialize)]
struct BaseFile {
    path: String,
    #[serde(default)]
    from: Option<String>,
    size: u64,
    sha256: String,
}

fn plain(name: &str) -> bool {
    (1..=100).contains(&name.len())
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// The manifest of the base model as text to keep, if everybody can get it.
pub(crate) fn base(v: &Value) -> Result<String> {
    let bad = |why: &str| refuse("invalid", why);
    let text = v.to_string();
    ensure!(
        text.len() <= LONGEST,
        bad("the base model has too many files")
    );
    let b = Base::deserialize(v).map_err(|_| bad("say which model it was trained on"))?;
    ensure!(
        plain(&b.name) && !b.license.trim().is_empty() && !b.files.is_empty(),
        bad("the base model needs a name, a licence and files")
    );
    let known = |at: &str| PLACES.iter().any(|p| at.starts_with(p));
    ensure!(
        known(&b.source) || (b.source.as_str(), b.name.as_str()) == INSIDE,
        bad("others cannot get this base model: it must be on huggingface.co or langrad.com")
    );
    for f in &b.files {
        let hex = f.sha256.len() == 64 && f.sha256.bytes().all(|b| b.is_ascii_hexdigit());
        let near = f
            .from
            .as_deref()
            .is_none_or(|a| !a.contains("://") || known(a));
        ensure!(
            plain(&f.path) && f.size > 0 && hex && near,
            bad("a file of the base model is not described well")
        );
    }
    Ok(text)
}

/// Questions answered right without and with what was learned
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Tests {
    /// Which questions, with their version
    pub suite: String,
    pub total: i64,
    pub before: i64,
    pub after: i64,
}

impl Tests {
    pub(crate) fn text(&self) -> Result<String> {
        ensure!(
            plain(&self.suite)
                && (1..=100_000).contains(&self.total)
                && (0..=self.total).contains(&self.before)
                && (0..=self.total).contains(&self.after),
            refuse("invalid", "these test results make no sense")
        );
        Ok(serde_json::to_string(self)?)
    }
}

/// What is shown of a kept manifest: its name, licence and size
pub(crate) fn short(kept: &str) -> Value {
    let Ok(b) = serde_json::from_str::<Base>(kept) else {
        return Value::Null;
    };
    let bytes: u64 = b.files.iter().map(|f| f.size).sum();
    serde_json::json!({"name": b.name, "license": b.license, "bytes": bytes})
}

pub(crate) fn tests(kept: &str) -> Option<Tests> {
    serde_json::from_str(kept).ok()
}
