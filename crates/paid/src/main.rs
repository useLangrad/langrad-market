//! Shares a worker and takes tokens for its answers.

use anyhow::{Context, Result, ensure};
use chain::node::{Network, Service};
use clap::Parser;
use engine::{Chat, Device, store::Store};
use learn::versions::Workers;
use paid::{Books, News, PaidDoor, Terms};
use share::{
    Card, Key, PAGE, RELAYS,
    host::{self, Open, Shared},
    link,
    model::ModelAnswerer,
    net::new_key,
};
use std::{
    fs,
    io::{BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, SystemTime},
};

#[derive(Parser)]
#[command(
    name = "langrad-paid",
    about = "Take tokens for the answers of your worker"
)]
struct Args {
    worker: String,
    /// Address of the token's contract. Copy it from where you launched the
    /// token, never from a search or a message.
    #[arg(long)]
    token: String,
    /// Your own wallet; payments go straight there
    #[arg(long)]
    wallet: String,
    /// Tokens for one pack of answers, two places after the point at most
    #[arg(long)]
    price: String,
    /// Answers in one pack
    #[arg(long, default_value_t = 10)]
    answers: i64,
    /// Take payments on the test network
    #[arg(long)]
    test_network: bool,
    /// Blocks to wait after a payment. The chain makes about nine a second.
    #[arg(long, default_value_t = 50)]
    blocks: u64,
    #[arg(long)]
    name: Option<String>,
    #[arg(long, default_value = "")]
    by: String,
    #[arg(long, default_value = "Hello! Ask me something.")]
    hello: String,
    #[arg(long, default_value = "")]
    about: String,
    /// Also stand in the public list
    #[arg(long)]
    public: bool,
    /// Answers in an hour, for all visitors together
    #[arg(long, default_value_t = 60)]
    most: usize,
    #[arg(long, default_value = "auto")]
    device: Device,
}

fn clock() -> i64 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    now.map_or(0, |d| d.as_secs() as i64)
}

fn random() -> u64 {
    getrandom::u64().unwrap_or_else(|_| clock() as u64)
}

/// The same key as `langrad share` uses, so the link stays the same.
fn key(home: &Path, worker: &str) -> Result<Key> {
    let folder = home.join("workers").join(worker);
    fs::create_dir_all(&folder)?;
    let file = folder.join("share.key");
    if file.exists() {
        return Key::from_hex(&fs::read_to_string(&file)?);
    }
    let key = new_key()?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&file)?.write_all(key.secret().as_bytes())?;
    Ok(key)
}

fn main() -> Result<()> {
    let a = Args::parse();
    let home = match std::env::var_os("LANGRAD_HOME") {
        Some(h) => PathBuf::from(h),
        None => std::env::home_dir()
            .context("no home folder found; set LANGRAD_HOME")?
            .join(".langrad"),
    };
    let network = if a.test_network {
        Network::Test
    } else {
        Network::Main
    };
    let active = Workers::open(&home)?.active(&a.worker)?;
    let key = key(&home, &a.worker)?;
    let node = Service::new(network.service())?;
    let me = key.public();
    let terms = Terms::new(&node, &me, &a.token, &a.wallet, &a.price, a.answers)?;
    println!("Price     {}", terms.line());
    println!("Network   {}", network.name());
    println!(
        "Token     {}  calls itself {}",
        chain::value::pretty(&terms.token),
        terms.symbol
    );
    println!("Paid to   {}", chain::value::pretty(&terms.wallet));
    println!("Anyone can make a token with any name, so compare the address of the token.");
    ensure!(
        std::io::stdin().is_terminal(),
        "a person has to confirm this at the keyboard"
    );
    print!("Is all of this right? [y/N] ");
    std::io::stdout().flush()?;
    let mut said = String::new();
    std::io::stdin().lock().read_line(&mut said)?;
    ensure!(said.trim().eq_ignore_ascii_case("y"), "not shared");

    let file = home.join(format!("paid-{}.db", network.number()));
    let door = PaidDoor {
        books: Books::open(&file)?,
        terms: terms.clone(),
        open: Open::new(a.most),
        clock,
        random,
    };
    let mut books = Books::open(&file)?;
    // Looks once now, so that a payment service that is down is seen at once.
    books.follow(&node, &terms, a.blocks, clock())?;
    let shared = Shared {
        card: Card {
            name: a.name.unwrap_or(a.worker),
            by: a.by,
            hello: a.hello,
            model: active.model.clone(),
            terms: terms.line(),
        },
        key,
        relays: RELAYS.map(String::from).to_vec(),
        listed: a.public,
    };
    ensure!(
        !a.public || shared.card.fit_for_list(),
        "the public list takes no links, and no name that contains Langrad"
    );
    let folder = Store::new(&home).path(&active.model)?;
    let answerer = ModelAnswerer {
        chat: Chat::load(&folder, a.device, 4096, active.adapter.as_deref())?,
        about: a.about,
        max_tokens: 512,
    };
    println!(
        "\n{}\n\nPress Enter to end it.",
        link(PAGE, &me, &shared.relays)
    );

    let stop = Arc::new(AtomicBool::new(false));
    let end = stop.clone();
    thread::spawn(move || {
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line).unwrap_or(0) > 0 {
            end.store(true, Ordering::Relaxed);
        }
    });
    let watched = stop.clone();
    let blocks = a.blocks;
    let watcher = thread::spawn(move || {
        while !watched.load(Ordering::Relaxed) {
            match books.follow(&node, &terms, blocks, clock()) {
                Ok(all) => {
                    for n in all {
                        match n {
                            News::Paid { amount, .. } => {
                                println!("paid: {amount} {}", terms.symbol)
                            }
                            News::Unknown { amount, payer, tx } => println!(
                                "{amount} {} from {payer} fit no offer, so nobody got answers for them ({tx})",
                                terms.symbol
                            ),
                        }
                    }
                }
                Err(e) => eprintln!("payments could not be read, trying again: {e:#}"),
            }
            thread::sleep(Duration::from_secs(4));
        }
    });
    host::run(&shared, answerer, door, &stop, |n| match n {
        host::News::Connected(n) => eprintln!("connected to {n} relays"),
        host::News::Answered { .. } => eprintln!("answered"),
        host::News::Refused { .. } => {}
        host::News::Failed(why) => eprintln!("an answer failed and was given back: {why}"),
    })?;
    stop.store(true, Ordering::Relaxed);
    let _ = watcher.join();
    println!("no longer shared");
    Ok(())
}
