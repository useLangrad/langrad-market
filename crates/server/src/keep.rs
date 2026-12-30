//! Keeps the books and the files of workers outside this computer, for a
//! server whose disk is emptied whenever it starts again. A change is answered
//! only after it was kept. If it cannot be kept, the program ends, and the next
//! start continues from the last state that was.

use anyhow::{Context, Result, bail, ensure};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

pub struct Keep {
    at: String,
    home: PathBuf,
    asks: ureq::Agent,
    books: Mutex<Books>,
    files: Mutex<HashSet<String>>,
}

struct Books {
    /// Sees by `data_version` that another connection wrote something
    db: Connection,
    seen: Option<i64>,
    /// Digest of what was kept last. Opening the books already counts as
    /// writing for `data_version`, so what is the same is not sent again.
    kept: Vec<u8>,
    /// Counts up with each kept state. Somebody else who also writes is noticed.
    version: u64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A copy without its first 100 bytes, which hold counters of the file format
fn content(whole: &[u8]) -> &[u8] {
    whole.get(100..).unwrap_or(whole)
}

impl Keep {
    /// Brings the last kept state here. Call it before the books are opened.
    pub fn fetch(at: &str, home: &Path) -> Result<Self> {
        let asks: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(120)))
            .http_status_as_error(false)
            .build()
            .into();
        let at = at.trim_end_matches('/').to_string();
        fs::create_dir_all(home)?;
        let books = home.join("market.db");
        ensure!(
            !books.exists(),
            "there are books in this folder already; --keep starts with an empty one"
        );
        let mut r = asks.get(format!("{at}/books")).call()?;
        let version = match r.status().as_u16() {
            // Only a clear "there is nothing yet" begins with empty books.
            404 => 0,
            200 => {
                let version = r.headers().get("x-version").context("no version")?;
                let version = version.to_str()?.parse()?;
                let new = home.join("market.new");
                let mut out = fs::File::create(&new)?;
                std::io::copy(&mut r.body_mut().as_reader(), &mut out)?;
                out.sync_all()?;
                fs::rename(new, &books)?;
                version
            }
            s => bail!("the kept books could not be read: {s}"),
        };
        let mut r = asks.get(format!("{at}/files")).call()?;
        ensure!(r.status() == 200, "the list of files could not be read");
        let files = serde_json::from_slice(&r.body_mut().read_to_vec()?)?;
        let db = Connection::open(&books)?;
        db.busy_timeout(Duration::from_secs(5))?;
        Ok(Self {
            at,
            home: home.into(),
            asks,
            books: Mutex::new(Books {
                db,
                seen: None,
                kept: Vec::new(),
                version,
            }),
            files: Mutex::new(files),
        })
    }

    /// Keeps the books if anything was written since the last time.
    pub fn books(&self) -> Result<()> {
        let mut b = lock(&self.books);
        let now: i64 = b.db.query_row("PRAGMA data_version", [], |r| r.get(0))?;
        if b.seen == Some(now) {
            return Ok(());
        }
        let copy = self.home.join("market.copy");
        let _ = fs::remove_file(&copy);
        b.db.execute("VACUUM INTO ?", [copy.to_string_lossy()])?;
        let whole = fs::read(&copy)?;
        fs::remove_file(&copy)?;
        let digest = Sha256::digest(content(&whole)).to_vec();
        if digest == b.kept {
            b.seen = Some(now);
            return Ok(());
        }
        let to = format!("{}/books?after={}", self.at, b.version);
        let r = self.asks.put(to).send(&whole[..])?;
        ensure!(
            r.status() == 200,
            "the books were not kept: {}. 409 means that another market writes to the same place",
            r.status()
        );
        b.version += 1;
        b.seen = Some(now);
        b.kept = digest;
        Ok(())
    }

    pub fn has(&self, digest: &str) -> bool {
        lock(&self.files).contains(digest)
    }

    /// Keeps the file of a worker that arrived whole.
    pub fn file(&self, digest: &str, at: &Path) -> Result<()> {
        if self.has(digest) {
            return Ok(());
        }
        let r = self
            .asks
            .put(format!("{}/files/{digest}", self.at))
            .send(fs::File::open(at)?)?;
        ensure!(r.status() == 200, "the file was not kept: {}", r.status());
        lock(&self.files).insert(digest.into());
        Ok(())
    }

    /// Brings a kept file back, if it is not here. It is checked like a new one.
    pub fn bring(&self, digest: &str, at: &Path) -> Result<()> {
        if at.exists() || !self.has(digest) {
            return Ok(());
        }
        let mut r = self
            .asks
            .get(format!("{}/files/{digest}", self.at))
            .call()?;
        ensure!(r.status() == 200, "the file is gone: {}", r.status());
        let mut body = r
            .body_mut()
            .with_config()
            .limit(crate::files::BIGGEST + 1)
            .reader();
        crate::files::take(at, digest, &mut body)
    }
}
