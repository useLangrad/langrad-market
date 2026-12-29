//! The files of workers, kept by their digest. Only numbers of a trained
//! add-on are taken: a safetensors file, which cannot hold a program.

use super::no;
use anyhow::{Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub const BIGGEST: u64 = 256 << 20;
const HEAD: u64 = 4 << 20;

pub fn path(home: &Path, digest: &str) -> Result<PathBuf> {
    ensure!(
        digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        no("invalid", "this is not a SHA-256")
    );
    Ok(home.join("files").join(digest))
}

/// Keeps the file only if it is whole, has this digest and is what it says.
pub fn take(at: &Path, digest: &str, from: &mut dyn Read) -> Result<()> {
    if at.exists() {
        return Ok(());
    }
    let folder = at.parent().expect("files are in a folder");
    fs::create_dir_all(folder)?;
    let new = folder.join(format!("{}.new", super::random()?));
    let result = (|| {
        let mut out = fs::File::create_new(&new)?;
        let (mut sum, mut size, mut part) = (Sha256::new(), 0, vec![0; 64 << 10]);
        loop {
            let n = from.read(&mut part)?;
            if n == 0 {
                break;
            }
            size += n as u64;
            ensure!(
                size <= BIGGEST,
                no("invalid", "the file is larger than 256 MB")
            );
            sum.update(&part[..n]);
            out.write_all(&part[..n])?;
        }
        ensure!(
            format!("{:x}", sum.finalize()) == digest,
            no(
                "conflict",
                "this is another file, or it did not arrive whole"
            )
        );
        out.sync_all()?;
        looks_right(&mut fs::File::open(&new)?, size)?;
        fs::rename(&new, at)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&new);
    }
    result
}

fn looks_right(file: &mut dyn Read, size: u64) -> Result<()> {
    let bad = || {
        no(
            "invalid",
            "this is not a safetensors file of a trained worker",
        )
    };
    let mut n = [0; 8];
    file.read_exact(&mut n).map_err(|_| bad())?;
    let head = u64::from_le_bytes(n);
    ensure!((2..=HEAD).contains(&head) && 8 + head <= size, bad());
    let mut text = vec![0; head as usize];
    file.read_exact(&mut text).map_err(|_| bad())?;
    let v: Value = serde_json::from_slice(&text).map_err(|_| bad())?;
    let all = v.as_object().ok_or_else(bad)?;
    let (rest, mut tensors, mut end) = (size - 8 - head, 0, 0);
    for (name, t) in all.iter().filter(|(n, _)| *n != "__metadata__") {
        let at = |i: usize| t["data_offsets"][i].as_u64();
        let (Some(a), Some(b)) = (at(0), at(1)) else {
            return Err(bad());
        };
        ensure!(
            a <= b && b <= rest && t["dtype"].is_string() && name.len() < 300,
            bad()
        );
        tensors += 1;
        end = end.max(b);
    }
    // Nothing may be hidden behind the last numbers.
    ensure!(tensors > 0 && end == rest, bad());
    Ok(())
}
