//! The market as a website. People sign in with a wallet; the server never has
//! a key and never sends a transaction. It hands out calls to sign, and
//! believes only the chain about payments.

mod files;
pub mod keep;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, ensure};
use chain::node::Node;
use keep::Keep;
use market::{
    Market, Refused,
    catalog::{Kind, Package},
    package::Tests,
    pay::Price,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// Seconds a sign-in lasts. A restart of the server ends all of them.
const SESSION: i64 = 12 * 3600;
/// Requests of one visitor in a minute
const OFTEN: u32 = 120;
/// Sign-in texts of one visitor in a minute
const TEXTS: u32 = 10;
/// Looks at the balance of one account in a minute; each asks the chain
const LOOKS: u32 = 10;
const LONGEST: u64 = 96 << 10;
/// What a connected Langrad may ask for. Everything about money, roles and
/// decisions needs the person on the page. Free licences are the exception.
const FOR_APPS: [(&str, &str); 12] = [
    ("GET", "/api/me"),
    ("GET", "/api/holder"),
    ("GET", "/api/workers"),
    ("GET", "/api/base"),
    ("GET", "/api/file"),
    ("GET", "/api/queue"),
    ("POST", "/api/submit"),
    ("POST", "/api/checked"),
    ("POST", "/api/offer"),
    ("POST", "/api/withdraw"),
    ("POST", "/api/buy"),
    ("POST", "/api/link/leave"),
];

pub const PAGE: [(&str, &str, &str); 5] = [
    (
        "/",
        "text/html; charset=utf-8",
        include_str!("../page/index.html"),
    ),
    (
        "/market.js",
        "text/javascript; charset=utf-8",
        include_str!("../page/market.js"),
    ),
    (
        "/market.css",
        "text/css; charset=utf-8",
        include_str!("../page/market.css"),
    ),
    // The same file as in Langrad, `apps/cli/src/app/glass.js`
    (
        "/glass.js",
        "text/javascript; charset=utf-8",
        include_str!("../page/glass.js"),
    ),
    (
        "/icon.svg",
        "image/svg+xml",
        include_str!("../page/icon.svg"),
    ),
];

macro_rules! picture {
    ($name:literal) => {
        (
            concat!("/", $name, ".webp"),
            "image/webp",
            include_bytes!(concat!("../page/img/", $name, ".webp")),
        )
    };
}
/// The pictures and fonts of the website of Langrad, and the window for wallets
const PICTURES: [(&str, &str, &[u8]); 9] = [
    // Made from the folder `wallet`; here because it is big and seldom changes
    (
        "/wallet.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../page/wallet.js"),
    ),
    picture!("hand"),
    picture!("walk"),
    picture!("work"),
    picture!("two"),
    picture!("person"),
    picture!("wave"),
    (
        "/text.woff2",
        "font/woff2",
        include_bytes!("../page/fonts/geist-latin-wght-normal.woff2"),
    ),
    (
        "/code.woff2",
        "font/woff2",
        include_bytes!("../page/fonts/geist-mono-latin-wght-normal.woff2"),
    ),
];

pub struct Ask<'a> {
    pub method: &'a str,
    /// With the part after the question mark
    pub url: &'a str,
    pub origin: Option<&'a str>,
    pub cookie: Option<&'a str>,
    /// The secret of a connected Langrad, instead of a cookie
    pub app: Option<&'a str>,
    /// Who asks, only to limit how often
    pub from: &'a str,
    pub body: &'a mut dyn Read,
}

pub enum Body {
    Text(String),
    /// A part of the page that never changes while the program runs
    Fixed(&'static [u8]),
    File(fs::File, String),
}

pub struct Answer {
    pub status: u16,
    pub kind: &'static str,
    pub cookie: Option<String>,
    pub body: Body,
}

impl Answer {
    fn json(status: u16, v: &Value) -> Self {
        Self {
            status,
            kind: "application/json",
            cookie: None,
            body: Body::Text(v.to_string()),
        }
    }
}

pub type Chain = Box<dyn Node + Send + Sync>;

pub struct App {
    home: PathBuf,
    node: Chain,
    keep: Option<Keep>,
    /// The Registry on the chain, where creators can enter their versions
    registry: Option<String>,
    sessions: Mutex<HashMap<String, (i64, i64)>>,
    asked: Mutex<HashMap<String, (i64, u32)>>,
}

fn no(code: &'static str, text: &str) -> anyhow::Error {
    Refused {
        code,
        text: text.into(),
    }
    .into()
}

fn random() -> Result<String> {
    let mut b = [0; 32];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// The price the operator wrote down, for `Price`
#[derive(Serialize, Deserialize)]
struct Written {
    usd: i64,
    tokens: i64,
    seen: i64,
    from: String,
}

pub fn write_price(home: &Path, usd_for_one: i64, from: &str, now: i64) -> Result<()> {
    ensure!(usd_for_one > 0, "the price must be above zero");
    let w = Written {
        // For a thousand tokens, so that a very low price keeps its places
        usd: usd_for_one,
        tokens: 1_000_000_000_000,
        seen: now,
        from: from.into(),
    };
    let new = home.join("price.json.new");
    fs::write(&new, serde_json::to_vec(&w)?)?;
    fs::rename(new, home.join("price.json"))?;
    Ok(())
}

fn price(home: &Path) -> Result<Price> {
    let raw = fs::read(home.join("price.json")).map_err(|_| {
        no(
            "closed",
            "this is not open yet: there is no price of the token",
        )
    })?;
    let w: Written = serde_json::from_slice(&raw).context("price.json is damaged")?;
    Ok(Price {
        usd: w.usd,
        tokens: w.tokens,
        seen: w.seen,
        from: w.from,
    })
}

/// Where the page of this market lives, as a browser names it
pub fn origin_of(site: &str) -> String {
    let local = site.starts_with("127.0.0.1:") || site.starts_with("localhost:");
    format!("http{}://{site}", if local { "" } else { "s" })
}

fn read<T: DeserializeOwned>(body: &mut dyn Read) -> Result<T> {
    let mut raw = Vec::new();
    body.take(LONGEST + 1).read_to_end(&mut raw)?;
    ensure!(
        raw.len() as u64 <= LONGEST,
        no("invalid", "this is too long")
    );
    serde_json::from_slice(&raw).map_err(|_| no("invalid", "this request is not complete"))
}

#[derive(Deserialize)]
struct Wallet {
    wallet: String,
}
#[derive(Deserialize)]
struct Signed {
    message: String,
    signature: String,
}
#[derive(Deserialize)]
struct Name {
    name: String,
}
#[derive(Deserialize)]
struct Submit {
    name: String,
    digest: String,
    about: String,
    terms: String,
    /// The manifest of the model it was trained on, or
    #[serde(default)]
    base: Value,
    /// a version on the market that was trained on the same model
    #[serde(default)]
    base_from: Option<i64>,
    #[serde(default)]
    tests: Option<Tests>,
    /// The first offer; it opens with the review.
    offer: Option<FirstOffer>,
}
#[derive(Deserialize)]
struct FirstOffer {
    kind: String,
    price: i64,
    days: Option<i64>,
    seats: i64,
}
#[derive(Deserialize)]
struct Checked {
    version: i64,
    digest: String,
    tests: Tests,
}
#[derive(Deserialize)]
struct Code {
    code: String,
}
#[derive(Deserialize)]
struct Secret {
    secret: String,
}
#[derive(Deserialize)]
struct NewOffer {
    version: i64,
    kind: String,
    price: i64,
    days: Option<i64>,
    seats: i64,
}
#[derive(Deserialize)]
struct Buy {
    offer: i64,
    price: i64,
    renew: bool,
    key: String,
}
#[derive(Deserialize)]
struct OnChain {
    version: i64,
    agent: u64,
    block: u64,
    tx: String,
}
#[derive(Deserialize)]
struct Id {
    id: i64,
}
#[derive(Deserialize)]
struct Dollars {
    usd: i64,
}
#[derive(Deserialize)]
struct Review {
    version: i64,
    digest: String,
    good: bool,
    note: String,
}
#[derive(Deserialize)]
struct Block {
    version: i64,
    why: String,
}
#[derive(Deserialize)]
struct Source {
    source: String,
}
#[derive(Deserialize)]
struct Decide {
    source: String,
    pay_back: bool,
}

impl App {
    pub fn new(home: &Path, node: Chain, keep: Option<Keep>) -> Self {
        Self {
            home: home.into(),
            node,
            keep,
            registry: None,
            sessions: Mutex::default(),
            asked: Mutex::default(),
        }
    }

    pub fn with_registry(mut self, registry: Option<String>) -> Self {
        self.registry = registry;
        self
    }

    /// Everything written so far is kept elsewhere too, if there is such a
    /// place. No answer may leave before.
    pub fn kept(&self) -> Result<()> {
        self.keep.as_ref().map_or(Ok(()), Keep::books)
    }

    fn there(&self, digest: &str) -> Result<bool> {
        let kept = self.keep.as_ref().is_some_and(|k| k.has(digest));
        Ok(kept || files::path(&self.home, digest)?.exists())
    }

    pub fn answer(&self, q: &mut Ask, now: i64) -> Answer {
        match self.route(q, now) {
            Ok(a) => a,
            Err(e) => {
                let (status, code, text) = match e.downcast_ref::<Refused>() {
                    Some(r) => {
                        let status = match r.code {
                            "missing" => 404,
                            "sign-in" => 401,
                            "denied" | "ended" => 403,
                            "conflict" => 409,
                            "limit" => 402,
                            "often" => 429,
                            "closed" | "off" | "stale" | "wait" => 503,
                            _ => 400,
                        };
                        (status, r.code, r.text.clone())
                    }
                    None => {
                        // What went wrong inside is for the operator only.
                        eprintln!("{} {}: {e:#}", q.method, q.url);
                        (500, "failed", "This did not work. Try again later.".into())
                    }
                };
                Answer::json(status, &json!({"error": code, "text": text}))
            }
        }
    }

    fn limit(&self, what: &str, most: u32, now: i64) -> Result<()> {
        let mut all = self.asked.lock().unwrap_or_else(|e| e.into_inner());
        let minute = now.div_euclid(60);
        if all.len() > 10_000 {
            all.retain(|_, (m, _)| *m == minute);
        }
        let seen = all.entry(what.into()).or_insert((minute, 0));
        if seen.0 != minute {
            *seen = (minute, 0);
        }
        seen.1 += 1;
        ensure!(
            seen.1 <= most,
            no("often", "too many requests. Wait a minute")
        );
        Ok(())
    }

    fn token(cookie: Option<&str>) -> Option<&str> {
        cookie?
            .split(';')
            .find_map(|c| c.trim().strip_prefix("langrad="))
    }

    fn who(&self, cookie: Option<&str>, now: i64) -> Result<i64> {
        let all = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        Self::token(cookie)
            .and_then(|t| all.get(t))
            .filter(|(_, until)| now < *until)
            .map(|(account, _)| *account)
            .ok_or_else(|| no("sign-in", "sign in with your wallet first"))
    }

    fn route(&self, q: &mut Ask, now: i64) -> Result<Answer> {
        let (path, query) = q.url.split_once('?').unwrap_or((q.url, ""));
        if q.method == "GET"
            && let Some((_, kind, text)) = PAGE.iter().find(|p| p.0 == path)
        {
            return Ok(Answer {
                status: 200,
                kind,
                cookie: None,
                body: Body::Text((*text).into()),
            });
        }
        if q.method == "GET"
            && let Some((_, kind, data)) = PICTURES.iter().find(|p| p.0 == path)
        {
            return Ok(Answer {
                status: 200,
                kind,
                cookie: None,
                body: Body::Fixed(data),
            });
        }
        self.limit(q.from, OFTEN, now)?;
        let mut m = Market::open(&self.home)?;
        let site = origin_of(&m.policy()?.site);
        // A cookie alone is not enough: the request must come from our page.
        // A program has no page. No website can make a browser send its secret,
        // and what it asks for before it has one changes nothing of anybody's.
        let app = match q.app {
            Some(secret) => {
                let allowed = FOR_APPS.contains(&(q.method, path))
                    || (q.method == "PUT" && path.starts_with("/api/file/"));
                ensure!(allowed, no("denied", "do this on the website"));
                Some(m.app_account(secret, now)?)
            }
            None => None,
        };
        let begins = ["/api/link/start", "/api/link/finish"].contains(&path);
        ensure!(
            q.method == "GET" || app.is_some() || begins || q.origin == Some(site.as_str()),
            no("denied", "only for this website")
        );
        let number = |name: &str| -> Result<i64> {
            query
                .split('&')
                .find_map(|p| p.strip_prefix(name)?.strip_prefix('='))
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| no("invalid", "a number is missing"))
        };
        let done = |v: Value| Ok(Answer::json(200, &v));
        let ok = || Ok(Answer::json(200, &json!({"ok": true})));
        let me = || app.map_or_else(|| self.who(q.cookie, now), Ok);
        match (q.method, path) {
            ("GET", "/api/state") => {
                let p = m.policy()?;
                done(json!({
                    "chain": p.chain, "token": p.token, "checkout": p.checkout, "payouts": p.payouts,
                    "credits": !p.checkout.is_empty() && price(&self.home).is_ok(),
                    "levels": p.levels, "sale": p.sale, "fund": m.public_fund()?, "paid_out": m.public_payouts()?,
                    "registry": self.registry,
                    "explorer": chain::node::Network::from_number(p.chain).ok().map(chain::node::Network::explorer),
                }))
            }
            ("GET", "/api/workers") => {
                let words = query.strip_prefix("q=").unwrap_or("");
                let mut all = Vec::new();
                for l in m.search(&plain(words))? {
                    let mut v = serde_json::to_value(&l)?;
                    v["offers"] = serde_json::to_value(m.offers(l.version)?)?;
                    all.push(v);
                }
                done(json!(all))
            }
            ("POST", "/api/challenge") => {
                self.limit(&format!("text {}", q.from), TEXTS, now)?;
                let w: Wallet = read(q.body)?;
                let wallet = chain::value::address(&w.wallet)
                    .map_err(|_| no("invalid", "this is not the address of a wallet"))?;
                done(json!({"message": m.challenge(&wallet, now)?}))
            }
            ("POST", "/api/sign-in") => {
                let s: Signed = read(q.body)?;
                let account = m.sign_in(&s.message, &s.signature, now)?;
                let token = random()?;
                let mut all = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                all.retain(|_, (_, until)| now < *until);
                all.insert(token.clone(), (account, now + SESSION));
                let secure = if site.starts_with("https") {
                    "; Secure"
                } else {
                    ""
                };
                Ok(Answer {
                    cookie: Some(format!(
                        "langrad={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={SESSION}{secure}"
                    )),
                    ..Answer::json(200, &json!({"ok": true}))
                })
            }
            ("POST", "/api/sign-out") => {
                if let Some(t) = Self::token(q.cookie) {
                    self.sessions
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(t);
                }
                Ok(Answer {
                    cookie: Some("langrad=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0".into()),
                    ..Answer::json(200, &json!({"ok": true}))
                })
            }
            ("POST", "/api/link/start") => {
                self.limit(&format!("link {}", q.from), TEXTS, now)?;
                let n: Name = read(q.body)?;
                let link = m.start_link(&n.name, now)?;
                let mut v = serde_json::to_value(&link)?;
                v["page"] = json!(format!("{site}/?link={}", link.code));
                done(v)
            }
            ("POST", "/api/link/finish") => {
                let s: Secret = read(q.body)?;
                done(json!({"app": m.finish_link(&s.secret, now)?}))
            }
            ("POST", "/api/link/look") => {
                let (_, c): (_, Code) = (me()?, read(q.body)?);
                done(json!({"name": m.link(&c.code, now)?}))
            }
            ("POST", "/api/link/allow") => {
                let (a, c): (_, Code) = (me()?, read(q.body)?);
                m.allow_link(a, &c.code, now)?;
                ok()
            }
            ("POST", "/api/link/remove") => {
                let (a, i): (_, Id) = (me()?, read(q.body)?);
                m.remove_app(a, i.id)?;
                ok()
            }
            ("POST", "/api/link/leave") => {
                m.leave_app(q.app.unwrap_or_default())?;
                ok()
            }
            ("GET", "/api/me") => {
                let a = me()?;
                let work = m.my_work(a)?;
                let there: Vec<bool> = work
                    .iter()
                    .map(|w| self.there(&w.digest).unwrap_or(false))
                    .collect();
                done(json!({
                    "pass": m.pass(a, now)?, "creator": m.creator_name(a)?, "work": work, "uploaded": there,
                    "licences": m.licences(a)?, "earned": m.earned(a, now)?, "roles": m.roles(a)?, "wallet": m.wallet(a)?,
                    "apps": m.apps(a)?,
                }))
            }
            // Only looks. The units of a day are claimed on the website.
            ("GET", "/api/holder") => {
                let a = me()?;
                let p = m.policy()?;
                if p.token.is_empty() {
                    return done(json!({"token": "", "levels": [], "pass": m.pass(a, now)?}));
                }
                self.limit(&format!("holder {a}"), LOOKS, now)?;
                let held = m.held(self.node.as_ref(), a, now)?;
                done(json!({
                    "token": p.token, "levels": p.levels, "pass": m.pass(a, now)?,
                    "standing": m.standing(&held)?,
                }))
            }
            ("POST", "/api/claim") => {
                let a = me()?;
                let held = m.held(self.node.as_ref(), a, now)?;
                done(serde_json::to_value(m.claim(a, &held, now)?)?)
            }
            ("POST", "/api/creator") => {
                let (a, n): (_, Name) = (me()?, read(q.body)?);
                m.become_creator(a, &n.name)?;
                ok()
            }
            ("POST", "/api/submit") => {
                let (a, s): (_, Submit) = (me()?, read(q.body)?);
                // Calls through a server of ours are not offered, so there is
                // no price for them.
                let base = match s.base_from {
                    Some(v) => m.base_of(Some(a), v)?,
                    None => s.base,
                };
                let p = Package {
                    name: s.name,
                    digest: s.digest,
                    about: s.about,
                    terms: s.terms,
                    base,
                    tests: s.tests,
                    read: 0,
                    write: 0,
                    sponsored: false,
                };
                let first = s.offer.map(|o| Ok::<_, anyhow::Error>((kind(&o.kind)?, o)));
                let first = first.transpose()?;
                let version = m.submit(a, &p, now)?;
                if let Some((kind, o)) = first {
                    m.offer(a, version, kind, o.price, o.days, o.seats)?;
                }
                done(json!({ "version": version }))
            }
            ("GET", "/api/bases") => done(json!(m.bases()?)),
            ("GET", "/api/base") => done(m.base_of(me().ok(), number("version")?)?),
            ("POST", "/api/checked") => {
                let (a, c): (_, Checked) = (me()?, read(q.body)?);
                m.checked(a, c.version, &c.digest, &c.tests)?;
                ok()
            }
            ("PUT", p) if p.starts_with("/api/file/") => {
                let (a, digest) = (me()?, &p["/api/file/".len()..]);
                let at = files::path(&self.home, digest)?;
                ensure!(
                    m.awaits_file(a, digest)?,
                    no("denied", "hand in the version first, then its file")
                );
                files::take(&at, digest, q.body)?;
                if let Some(k) = &self.keep {
                    k.file(digest, &at)?;
                }
                ok()
            }
            ("GET", "/api/file") => {
                let a = me()?;
                let (_, digest) = if query.starts_with("licence=") {
                    // One seat for one account; more seats are for programs.
                    let v = m.may_use(number("licence")?, a, &format!("account:{a}"), true, now)?;
                    m.file_of(v)?
                } else {
                    (0, m.file_to_look_at(a, number("version")?)?)
                };
                let at = files::path(&self.home, &digest)?;
                if let Some(k) = &self.keep {
                    k.bring(&digest, &at)?;
                }
                let file = fs::File::open(at)
                    .map_err(|_| no("missing", "the file was not handed in yet"))?;
                Ok(Answer {
                    status: 200,
                    kind: "application/octet-stream",
                    cookie: None,
                    body: Body::File(file, format!("worker-{}.safetensors", &digest[..12])),
                })
            }
            ("POST", "/api/offer") => {
                let (a, o): (_, NewOffer) = (me()?, read(q.body)?);
                done(
                    json!({"offer": m.offer(a, o.version, kind(&o.kind)?, o.price, o.days, o.seats)?}),
                )
            }
            ("POST", "/api/onchain") => {
                let (a, o): (_, OnChain) = (me()?, read(q.body)?);
                self.limit(&format!("text {}", q.from), TEXTS, now)?;
                let registry = self.registry.as_deref();
                let registry = registry
                    .ok_or_else(|| no("missing", "this market enters nothing on the chain"))?;
                let node = self.node.as_ref();
                done(serde_json::to_value(m.record(
                    node, registry, a, o.version, o.agent, o.block, &o.tx,
                )?)?)
            }
            ("POST", "/api/withdraw") => {
                let (a, i): (_, Id) = (me()?, read(q.body)?);
                m.withdraw(a, i.id)?;
                ok()
            }
            ("POST", "/api/buy") => {
                let (a, b): (_, Buy) = (me()?, read(q.body)?);
                ensure!(
                    (8..=64).contains(&b.key.len()),
                    no("invalid", "the key of this order is missing")
                );
                ensure!(
                    app.is_none() || (b.price == 0 && !b.renew),
                    no("denied", "buy this on the website")
                );
                done(json!({"licence": m.buy(a, b.offer, b.price, b.renew, &b.key, now)?}))
            }
            ("POST", "/api/stop-renewal") => {
                let (a, i): (_, Id) = (me()?, read(q.body)?);
                m.stop_renewal(a, i.id)?;
                ok()
            }
            ("POST", "/api/dispute") => {
                let (a, s): (_, Source) = (me()?, read(q.body)?);
                m.dispute(a, &s.source, now)?;
                ok()
            }
            ("POST", "/api/quote") => {
                let (a, d): (_, Dollars) = (me()?, read(q.body)?);
                let quote = m.quote(a, d.usd, &price(&self.home)?, now)?;
                done(json!({"calls": m.payment_calls(&quote)?, "quote": quote}))
            }
            ("GET", "/api/queue") => done(json!(m.queue(me()?)?)),
            ("POST", "/api/review") => {
                let (a, r): (_, Review) = (me()?, read(q.body)?);
                ensure!(
                    !r.good || self.there(&r.digest)?,
                    no("conflict", "there is no file to look at yet")
                );
                m.review(a, r.version, &r.digest, r.good, &r.note)?;
                ok()
            }
            ("POST", "/api/block") => {
                let (a, b): (_, Block) = (me()?, read(q.body)?);
                m.block(a, b.version, &b.why)?;
                ok()
            }
            ("GET", "/api/disputes") => done(json!(m.disputes(me()?)?)),
            ("POST", "/api/decide") => {
                let (a, d): (_, Decide) = (me()?, read(q.body)?);
                m.decide(a, &d.source, d.pay_back, now)?;
                ok()
            }
            ("GET", "/api/payouts") => done(json!(m.payouts(me()?)?)),
            ("POST", "/api/payout/propose") => {
                done(json!({"payout": m.propose_payout(me()?, &price(&self.home)?, now)?}))
            }
            ("POST", "/api/payout/approve") => {
                let (a, i): (_, Id) = (me()?, read(q.body)?);
                m.approve_payout(a, i.id)?;
                ok()
            }
            ("POST", "/api/payout/cancel") => {
                let (a, i): (_, Id) = (me()?, read(q.body)?);
                m.cancel_payout(a, i.id, now)?;
                ok()
            }
            ("POST", "/api/payout/calls") => {
                let (a, i): (_, Id) = (me()?, read(q.body)?);
                ensure!(
                    m.roles(a)?.iter().any(|r| r == "payer"),
                    no("denied", "this account may not do that")
                );
                done(json!({"calls": m.payout_calls(i.id)?, "lines": m.payout_lines(i.id)?}))
            }
            _ => Err(no("missing", "there is nothing here")),
        }
    }
}

/// Words of a search as a browser writes them into an address
fn kind(word: &str) -> Result<Kind> {
    match word {
        "personal" => Ok(Kind::Personal),
        "commercial" => Ok(Kind::Commercial),
        _ => Err(no("invalid", "choose personal or commercial")),
    }
}

fn plain(text: &str) -> String {
    let b = text.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() && out.len() < 200 {
        let hex = |n: usize| b.get(n).and_then(|c| (*c as char).to_digit(16));
        match b[i] {
            b'+' => out.push(b' '),
            b'%' => match (hex(i + 1), hex(i + 2)) {
                (Some(x), Some(y)) => {
                    out.push((16 * x + y) as u8);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
