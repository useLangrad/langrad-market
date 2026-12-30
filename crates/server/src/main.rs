//! Runs the market and holds the operator's own commands.

use anyhow::{Context, Result, ensure};
use chain::node::{Network, Service};
use clap::{Parser, Subcommand};
use market::{Market, Policy, official_token};
use server::{App, Ask, Body, keep::Keep, origin_of, write_price};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, SystemTime},
};
use tiny_http::{Header, Response, Server};

#[derive(Parser)]
#[command(name = "langrad-market", about = "The market for trained workers")]
struct Args {
    /// Folder for the books and the files
    #[arg(long, env = "LANGRAD_MARKET_HOME")]
    home: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Use the rules in this file from now on: shares, levels, times, addresses
    Rules { file: PathBuf },
    /// What is open, what is missing, and whether the books add up
    Status,
    /// Let a wallet that has signed in review, decide disputes or pay out
    Role {
        wallet: String,
        #[arg(value_parser = ["reviewer", "arbiter", "payer"])]
        role: String,
    },
    /// Dollars for 1000 tokens, such as 0.25, and where the price is from
    Price { dollars: String, from: String },
    /// Run the website. Put a server with https in front of it.
    Serve {
        #[arg(long, default_value = "127.0.0.1:8080")]
        listen: String,
        /// The block in which the checkout was deployed
        #[arg(long, default_value_t = 0)]
        start: u64,
        /// Header in which the server in front names the visitor
        #[arg(long)]
        visitor: Option<String>,
        /// Address of a place that keeps the books and the files, for a server
        /// whose disk is emptied with each start
        #[arg(long)]
        keep: Option<String>,
        /// Use the rules in this file, if they are not the ones in use
        #[arg(long)]
        rules: Option<PathBuf>,
        /// Wallets that review, once they have signed in, with commas between
        #[arg(
            long,
            env = "LANGRAD_MARKET_REVIEWERS",
            value_delimiter = ',',
            default_value = ""
        )]
        reviewers: Vec<String>,
        /// Address of the Registry on the chain, where creators can enter their versions
        #[arg(long, env = "LANGRAD_MARKET_REGISTRY")]
        registry: Option<String>,
    },
}

fn clock() -> i64 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    now.map_or(0, |d| d.as_secs() as i64)
}

/// `0.25` as 250000 millionths
fn millionths(text: &str) -> Result<i64> {
    let (a, b) = text.split_once('.').unwrap_or((text, ""));
    ensure!(
        !a.is_empty()
            && a.len() <= 9
            && b.len() <= 6
            && (a.to_string() + b).bytes().all(|c| c.is_ascii_digit()),
        "write the price like 0.25, with six places after the point at most"
    );
    Ok(a.parse::<i64>()? * 1_000_000 + format!("{b:0<6}").parse::<i64>()?)
}

fn service(p: &Policy) -> Result<Service> {
    Service::new(Network::from_number(p.chain)?.service())
}

fn main() -> Result<()> {
    let a = Args::parse();
    // The kept books come first, or they would be opened empty.
    let kept = match &a.command {
        Command::Serve { keep: Some(at), .. } => Some(Keep::fetch(at, &a.home)?),
        _ => None,
    };
    let mut m = Market::open(&a.home)?;
    match a.command {
        Command::Rules { file } => use_rules(&mut m, &file)?,
        Command::Status => {
            let p = m.policy()?;
            let say = |at: &str| {
                if at.is_empty() {
                    "not there yet".into()
                } else {
                    at.to_string()
                }
            };
            println!("site      {}", origin_of(&p.site));
            println!("chain     {}", p.chain);
            println!("token     {}", say(&p.token));
            println!("checkout  {}", say(&p.checkout));
            println!("payouts   {}", say(&p.payouts));
            m.audit()?;
            println!("the books add up");
        }
        Command::Role { wallet, role } => {
            let account = m.account_of(&wallet)?;
            m.give_role(account, &role)?;
            println!("{wallet} is a {role} now");
        }
        Command::Price { dollars, from } => {
            write_price(&a.home, millionths(&dollars)?, &from, clock())?;
            println!(
                "written; it is used until it is {} seconds old",
                m.policy()?.fresh
            );
        }
        Command::Serve {
            listen,
            start,
            visitor,
            keep: _,
            rules,
            reviewers,
            registry,
        } => {
            if let Some(file) = rules {
                use_rules(&mut m, &file)?;
            }
            let p = m.policy()?;
            ensure!(
                p.checkout.is_empty() || start > 0,
                "--start is missing: the block in which the checkout was deployed"
            );
            if !p.token.is_empty() {
                m.check_contracts(&service(&p)?)?;
            }
            let registry = registry.filter(|r| !r.trim().is_empty());
            let registry = registry.map(|r| chain::value::address(&r)).transpose()?;
            let app = App::new(&a.home, Box::new(service(&p)?), kept).with_registry(registry);
            let app = Arc::new(app);
            let server =
                Arc::new(Server::http(&listen).map_err(|e| anyhow::anyhow!("{listen}: {e}"))?);
            println!(
                "the market is at {}, listening on {listen}",
                origin_of(&p.site)
            );
            for _ in 0..16 {
                let (app, server, visitor) = (app.clone(), server.clone(), visitor.clone());
                thread::spawn(move || {
                    loop {
                        match server.recv() {
                            Ok(r) => one(&app, r, visitor.as_deref()),
                            Err(e) => eprintln!("a request was lost: {e}"),
                        }
                    }
                });
            }
            loop {
                if let Err(e) = round(&mut m, start).and_then(|()| review_by(&mut m, &reviewers)) {
                    eprintln!("the round did not finish, trying again: {e:#}");
                }
                kept_or_end(&app);
                thread::sleep(Duration::from_secs(15));
            }
        }
    }
    Ok(())
}

/// The rules in a file count from now on, unless they already do.
fn use_rules(m: &mut Market, file: &Path) -> Result<()> {
    let mut p: Policy = serde_json::from_slice(&fs::read(file)?)
        .with_context(|| format!("reading {}", file.display()))?;
    let main = p.chain == Network::Main.number();
    if p.token.is_empty() && main {
        p.token = official_token().into();
    }
    ensure!(
        !main || p.token.eq_ignore_ascii_case(official_token()),
        "the token in the rules is not the one in token.address"
    );
    if !p.token.is_empty() {
        // Before anybody can pay to a wrong address
        Market::check_rules(&p, &service(&p)?)?;
    }
    if let Ok(old) = m.policy()
        && serde_json::to_value(old)? == serde_json::to_value(&p)?
    {
        println!("these rules count already");
        return Ok(());
    }
    println!("rules {} count from now on", m.set_policy(&p, clock())?);
    Ok(())
}

fn review_by(m: &mut Market, wallets: &[String]) -> Result<()> {
    for wallet in wallets.iter().map(|w| w.trim()).filter(|w| !w.is_empty()) {
        // Somebody who has not signed in yet has no account.
        if let Ok(account) = m.account_of(wallet)
            && !m.roles(account)?.iter().any(|r| r == "reviewer")
        {
            m.give_role(account, "reviewer")?;
            println!("{wallet} is a reviewer now");
        }
    }
    Ok(())
}

/// Nothing may be answered that would be forgotten. The next start continues
/// from the last state that was kept.
fn kept_or_end(app: &App) {
    if let Err(e) = app.kept() {
        eprintln!("ending, because the last change was not kept: {e:#}");
        std::process::exit(1);
    }
}

/// What has to be done again and again
fn round(m: &mut Market, start: u64) -> Result<()> {
    let (p, now) = (m.policy()?, clock());
    m.close_days(now)?;
    m.renew(now)?;
    m.end_jobs(now)?;
    if !p.checkout.is_empty() {
        let news = m.follow(&service(&p)?, start, now)?;
        for what in &news.problems {
            eprintln!("a person must look at this payment: {what}");
        }
    }
    Ok(())
}

fn one(app: &App, mut r: tiny_http::Request, visitor: Option<&str>) {
    let get = |name: &str| {
        r.headers()
            .iter()
            .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
            .map(|h| h.value.as_str().to_string())
    };
    let (origin, cookie) = (get("Origin"), get("Cookie"));
    let secret = get("Authorization").and_then(|a| a.strip_prefix("Bearer ").map(String::from));
    let from = visitor
        .and_then(get)
        .or_else(|| r.remote_addr().map(|a| a.ip().to_string()))
        .unwrap_or_default();
    // The same answer; the body is left out when it is sent.
    let method = match r.method() {
        tiny_http::Method::Head => "GET".into(),
        m => m.to_string(),
    };
    let url = r.url().to_string();
    let a = app.answer(
        &mut Ask {
            method: &method,
            url: &url,
            origin: origin.as_deref(),
            cookie: cookie.as_deref(),
            app: secret.as_deref(),
            from: &from,
            body: r.as_reader(),
        },
        clock(),
    );
    kept_or_end(app);
    let mut heads = vec![
        ("Content-Type", a.kind.to_string()),
        (
            "Cache-Control",
            match a.body {
                Body::Fixed(_) => "public, max-age=86400".into(),
                _ => "no-store".into(),
            },
        ),
        ("X-Content-Type-Options", "nosniff".into()),
        ("Referrer-Policy", "no-referrer".into()),
        (
            // The hash is of an empty style, which the window of Privy fills by itself.
            "Content-Security-Policy",
            "default-src 'none'; script-src 'self'; \
             style-src 'self' 'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=' \
             'sha256-QlwpTd7Ve6xx/zCJuRcdEKxpvG41xq7uvysQt5tkwaY='; \
             connect-src 'self' https://auth.privy.io; frame-src https://auth.privy.io; \
             img-src 'self' data:; font-src 'self'; \
             base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
                .into(),
        ),
    ];
    heads.extend(a.cookie.map(|c| ("Set-Cookie", c)));
    let (body, size): (Box<dyn Read + Send>, Option<usize>) = match a.body {
        Body::Text(t) => {
            let n = t.len();
            (Box::new(std::io::Cursor::new(t)), Some(n))
        }
        Body::Fixed(b) => (Box::new(b), Some(b.len())),
        Body::File(f, name) => {
            heads.push((
                "Content-Disposition",
                format!("attachment; filename=\"{name}\""),
            ));
            let n = f.metadata().ok().map(|d| d.len() as usize);
            (Box::new(f), n)
        }
    };
    let heads = heads
        .iter()
        .filter_map(|(k, v)| Header::from_bytes(k.as_bytes(), v.as_bytes()).ok())
        .collect();
    // A visitor who has left is nothing to worry about.
    let _ = r.respond(Response::new(a.status.into(), heads, body, size, None));
}

#[cfg(test)]
#[test]
fn prices() {
    assert_eq!(millionths("0.25").unwrap(), 250_000);
    assert_eq!(millionths("12").unwrap(), 12_000_000);
    assert_eq!(millionths("0.000001").unwrap(), 1);
    for bad in ["", ".5", "-1", "1.0000001", "1,5", "x"] {
        assert!(millionths(bad).is_err(), "{bad}");
    }
}
