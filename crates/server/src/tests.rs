use super::*;
use chain::node::Ask as ChainAsk;
use market::{Policy, Shares};
use sha2::{Digest, Sha256};
use std::sync::Arc;

const NOW: i64 = 1_798_502_400;
const SITE: &str = "https://market.test";

struct Silent;
impl Node for Silent {
    fn ask(&self, _: &ChainAsk) -> Result<Value> {
        anyhow::bail!("nobody should ask the chain here")
    }
}

struct Place(App, PathBuf);
impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.1);
    }
}

fn shares(creator: i64, langrad: i64) -> Shares {
    Shares {
        creator,
        compute: 0,
        langrad,
        fund: 0,
    }
}

fn place() -> Place {
    let home = std::env::temp_dir().join(format!("langrad-server-{}", random().unwrap()));
    let p = Policy {
        site: "market.test".into(),
        chain: 4663,
        token: String::new(),
        checkout: String::new(),
        payouts: String::new(),
        unit: 10,
        levels: vec![],
        paid: shares(1, 1),
        sponsored: shares(1, 0),
        sale: shares(9, 1),
        hold: 86_400,
        least_payout: 1,
        review: 86_400,
        quote: 900,
        fresh: 900,
    };
    Market::open(&home).unwrap().set_policy(&p, NOW).unwrap();
    Place(App::new(&home, Box::new(Silent), None), home)
}

impl Place {
    fn ask(&self, method: &str, url: &str, cookie: &str, mut body: &[u8]) -> (u16, Value) {
        let a = self.0.answer(
            &mut Ask {
                method,
                url,
                origin: Some(SITE),
                cookie: Some(cookie),
                app: None,
                from: cookie,
                body: &mut body,
            },
            NOW,
        );
        let v = match a.body {
            Body::Fixed(_) => Value::Null,
            Body::Text(t) => serde_json::from_str(&t).unwrap_or(Value::Null),
            Body::File(mut f, _) => {
                let mut all = Vec::new();
                f.read_to_end(&mut all).unwrap();
                json!(all.len())
            }
        };
        (a.status, v)
    }

    fn post(&self, url: &str, cookie: &str, v: &Value) -> (u16, Value) {
        self.ask("POST", url, cookie, v.to_string().as_bytes())
    }

    /// Somebody who has signed in, without the wallet: that is tested in `market`.
    fn person(&self, n: u8) -> String {
        let db = rusqlite::Connection::open(self.1.join("market.db")).unwrap();
        let wallet = format!("0x{}", format!("{n:02x}").repeat(20));
        db.execute(
            "INSERT INTO accounts (wallet, created) VALUES (?, 0)",
            [&wallet],
        )
        .unwrap();
        let token = random().unwrap();
        self.0
            .sessions
            .lock()
            .unwrap()
            .insert(token.clone(), (db.last_insert_rowid(), NOW + 60));
        format!("langrad={token}")
    }

    /// Asked by a program: no cookie, no page
    fn by_app(&self, app: Option<&str>, method: &str, url: &str, v: &Value) -> (u16, Value) {
        let raw = v.to_string();
        let a = self.0.answer(
            &mut Ask {
                method,
                url,
                origin: None,
                cookie: None,
                app,
                from: url,
                body: &mut raw.as_bytes(),
            },
            NOW,
        );
        let Body::Text(t) = a.body else {
            return (a.status, Value::Null);
        };
        (a.status, serde_json::from_str(&t).unwrap_or(Value::Null))
    }

    fn role(&self, n: u8, role: &str) {
        let mut m = Market::open(&self.1).unwrap();
        let wallet = format!("0x{}", format!("{n:02x}").repeat(20));
        let account = m.account_of(&wallet).unwrap();
        m.give_role(account, role).unwrap();
    }
}

fn worker() -> (Vec<u8>, String) {
    let head = br#"{"a":{"dtype":"F32","shape":[1],"data_offsets":[0,4]}}"#;
    let mut all = (head.len() as u64).to_le_bytes().to_vec();
    all.extend(head);
    all.extend([0; 4]);
    let digest = format!("{:x}", Sha256::digest(&all));
    (all, digest)
}

fn package(digest: &str) -> Value {
    json!({
        "name": "rust", "digest": digest, "about": "Rust <b>", "terms": "any",
        "base": {
            "name": "langrad-tiny", "license": "MIT", "source": "built-in", "revision": "1",
            "files": [{"path": "config.json", "size": 1, "sha256": digest}],
        },
        "tests": {"suite": "general-1", "total": 25, "before": 18, "after": 18},
    })
}

#[test]
fn a_free_worker_goes_from_its_creator_to_a_buyer_without_a_token() {
    let p = place();
    let [maker, reviewer, buyer] = [1, 2, 3].map(|n| p.person(n));
    p.role(2, "reviewer");
    let (file, digest) = worker();
    let at = format!("/api/file/{digest}");
    assert_eq!(
        p.post("/api/creator", &maker, &json!({"name": "mira"})).0,
        200
    );
    assert_eq!(
        p.ask("PUT", &at, &maker, &file).0,
        403,
        "nothing was handed in"
    );
    let package = package(&digest);
    let (status, v) = p.post("/api/submit", &maker, &package);
    assert_eq!(status, 200, "{v}");
    let version = v["version"].as_i64().unwrap();

    // Not without the file, not a damaged one, and not from somebody else
    let yes = json!({"version": version, "digest": digest, "good": true, "note": ""});
    assert_eq!(p.post("/api/review", &reviewer, &yes).0, 409);
    assert_eq!(p.ask("PUT", &at, &maker, &file[1..]).0, 409);
    assert_eq!(p.ask("PUT", &at, &buyer, &file).0, 403);
    assert_eq!(p.ask("PUT", &at, &maker, &file).0, 200);
    let look = format!("/api/file?version={version}");
    assert_eq!(p.ask("GET", &look, &buyer, b"").0, 403);
    assert_eq!(
        p.ask("GET", &look, &reviewer, b""),
        (200, json!(file.len()))
    );
    assert_eq!(p.post("/api/review", &maker, &yes).0, 403);
    let results = json!({"version": version, "digest": digest, "tests": package["tests"]});
    assert_eq!(p.post("/api/review", &reviewer, &yes).0, 409, "not tested");
    assert_eq!(p.post("/api/checked", &maker, &results).0, 403);
    assert_eq!(p.post("/api/checked", &reviewer, &results).0, 200);
    assert_eq!(p.post("/api/review", &reviewer, &yes).0, 200);

    let offer = |price: i64| json!({"version": version, "kind": "personal", "price": price, "days": null, "seats": 1});
    let free = p.post("/api/offer", &maker, &offer(0)).1["offer"].clone();
    let paid = p.post("/api/offer", &maker, &offer(5_000_000)).1["offer"].clone();
    let list = p.ask("GET", "/api/workers?q=r%75st", "", b"").1;
    assert_eq!(list[0]["id"], "mira/rust@v1");
    assert_eq!(list[0]["offers"].as_array().unwrap().len(), 2);

    let buy = |o: &Value, price: i64| json!({"offer": o, "price": price, "renew": false, "key": "12345678"});
    assert_eq!(p.post("/api/buy", "", &buy(&free, 0)).0, 401);
    let (status, v) = p.post("/api/buy", &buyer, &buy(&free, 0));
    assert_eq!(status, 200, "{v}");
    let again = p.post("/api/buy", &buyer, &buy(&free, 0)).1;
    assert_eq!(v, again, "the same order is bought once");
    let get = format!("/api/file?licence={}", v["licence"]);
    assert_eq!(p.ask("GET", &get, &buyer, b""), (200, json!(file.len())));
    assert_eq!(
        p.ask("GET", &get, &reviewer, b"").0,
        404,
        "not their licence"
    );
    let other = json!({"offer": paid, "price": 5_000_000, "renew": false, "key": "abcdefgh"});
    assert_eq!(p.post("/api/buy", &buyer, &other).0, 402, "no credits");

    let block = json!({"version": version, "why": "not safe"});
    assert_eq!(p.post("/api/block", &reviewer, &block).0, 200);
    assert_eq!(p.ask("GET", &get, &buyer, b"").0, 403);
}

#[test]
fn what_needs_the_token_is_closed_until_it_is_there() {
    let p = place();
    let me = p.person(1);
    p.role(1, "payer");
    write_price(&p.1, 250_000, "test", NOW).unwrap();
    let state = p.ask("GET", "/api/state", "", b"").1;
    assert_eq!(
        (&state["token"], &state["credits"]),
        (&json!(""), &json!(false))
    );
    for (url, body) in [
        ("/api/quote", json!({"usd": 10_000_000})),
        ("/api/claim", json!({})),
        ("/api/payout/propose", json!({})),
    ] {
        let (status, v) = p.post(url, &me, &body);
        assert_eq!((status, &v["error"]), (503, &json!("closed")), "{url}: {v}");
    }
}

#[test]
fn a_quote_gives_the_exact_calls_to_sign() {
    let p = place();
    let me = p.person(1);
    let mut m = Market::open(&p.1).unwrap();
    let mut rules = m.policy().unwrap();
    rules.token = format!("0x{}", "aa".repeat(20));
    rules.checkout = format!("0x{}", "bb".repeat(20));
    m.set_policy(&rules, NOW).unwrap();
    let ask = json!({"usd": 1_000_000});
    assert_eq!(
        p.post("/api/quote", &me, &ask).1["error"],
        "closed",
        "no price"
    );
    write_price(&p.1, 250_000, "test", NOW - 901).unwrap();
    assert_eq!(p.post("/api/quote", &me, &ask).1["error"], "stale");
    write_price(&p.1, 250_000, "test", NOW).unwrap();
    let v = p.post("/api/quote", &me, &ask).1;
    // A dollar at 0.25 dollars for 1000 tokens is 4000 tokens.
    assert_eq!(v["quote"]["tokens"], 4_000_000_000_000_i64);
    let amount = format!("{:064x}", 4000 * 10_u128.pow(18));
    let allow = format!("0x095ea7b3{}{}{amount}", "0".repeat(24), "bb".repeat(20));
    assert_eq!(
        (&v["calls"][0]["to"], &v["calls"][0]["data"]),
        (&json!(rules.token), &json!(allow))
    );
    let pay = v["calls"][1]["data"].as_str().unwrap();
    let order = &v["quote"]["id"].as_str().unwrap()[2..];
    assert_eq!(v["calls"][1]["to"], rules.checkout);
    assert_eq!(pay[10..], format!("{order}{amount}{:064x}", NOW + 900));
}

#[test]
fn strangers_and_other_websites_get_nothing() {
    let p = place();
    let me = p.person(1);
    let mut none: &[u8] = b"{}";
    let a = p.0.answer(
        &mut Ask {
            method: "POST",
            url: "/api/creator",
            origin: Some("https://bad.test"),
            cookie: Some(&me),
            app: None,
            from: "x",
            body: &mut none,
        },
        NOW,
    );
    assert_eq!(a.status, 403);
    for url in ["/api/queue", "/api/disputes", "/api/payouts"] {
        assert_eq!(p.ask("GET", url, "", b"").0, 401, "{url}");
        assert_eq!(p.ask("GET", url, &me, b"").0, 403, "{url}");
    }
    assert_eq!(p.post("/api/payout/calls", &me, &json!({"id": 1})).0, 403);
    assert_eq!(p.ask("PUT", "/api/file/..%2f..%2fx", &me, b"").0, 400);
    assert_eq!(
        p.0.who(Some(&me), NOW + 61).unwrap_err().to_string(),
        "sign in with your wallet first"
    );
    let often = (0..200).map(|_| p.ask("GET", "/api/state", "often", b"").0);
    assert_eq!(often.filter(|s| *s == 429).count(), 80);
}

#[test]
fn only_a_whole_safetensors_file_is_kept() {
    let p = place();
    let mut bad = vec![b"MZ a program".to_vec()];
    let mut more = worker().0;
    more.push(1); // hidden behind the numbers
    bad.push(more);
    for file in bad {
        let digest = format!("{:x}", Sha256::digest(&file));
        let at = files::path(&p.1, &digest).unwrap();
        assert!(files::take(&at, &digest, &mut file.as_slice()).is_err());
        assert_eq!(fs::read_dir(p.1.join("files")).unwrap().count(), 0);
    }
}

#[test]
fn a_connected_program_can_hand_in_but_not_spend_or_decide() {
    let p = place();
    let maker = p.person(1);
    let none = json!({});
    let (_, l) = p.by_app(None, "POST", "/api/link/start", &json!({"name": "Mac"}));
    let code = json!({"code": l["code"]});
    assert_eq!(
        l["page"],
        format!("{SITE}/?link={}", l["code"].as_str().unwrap())
    );
    let secret = json!({"secret": l["secret"]});
    assert!(p.by_app(None, "POST", "/api/link/finish", &secret).1["app"].is_null());
    assert_eq!(
        p.by_app(None, "POST", "/api/link/allow", &code).0,
        403,
        "no page"
    );
    assert_eq!(p.post("/api/link/look", &maker, &code).1["name"], "Mac");
    assert_eq!(p.post("/api/link/allow", &maker, &code).0, 200);
    let app = p.by_app(None, "POST", "/api/link/finish", &secret).1["app"].clone();
    let app = app.as_str();
    assert_eq!(p.by_app(app, "GET", "/api/me", &none).0, 200);
    assert_eq!(p.by_app(Some("app-x"), "GET", "/api/me", &none).0, 401);

    p.post("/api/creator", &maker, &json!({"name": "mira"}));
    let (_, digest) = worker();
    let (status, v) = p.by_app(app, "POST", "/api/submit", &package(&digest));
    assert_eq!(status, 200, "{v}");
    // Money, roles and decisions stay with the person.
    p.role(1, "payer");
    p.role(1, "reviewer");
    for at in [
        "quote",
        "claim",
        "review",
        "block",
        "decide",
        "creator",
        "stop-renewal",
        "link/allow",
        "link/remove",
        "payout/propose",
        "payout/approve",
        "sign-out",
    ] {
        let (status, v) = p.by_app(app, "POST", &format!("/api/{at}"), &none);
        assert_eq!(
            (status, &v["text"]),
            (403, &json!("do this on the website")),
            "{at}"
        );
    }
    let buy = json!({"offer": 1, "price": 5, "renew": false, "key": "12345678"});
    assert_eq!(
        p.by_app(app, "POST", "/api/buy", &buy).1["text"],
        "buy this on the website"
    );
    assert_eq!(p.by_app(app, "POST", "/api/link/leave", &none).0, 200);
    assert_eq!(p.by_app(app, "GET", "/api/me", &none).0, 401);
}

/// Handed in on the page itself: the model is one that is on the market
/// already, and only a reviewer has measured anything.
#[test]
fn a_file_is_handed_in_on_the_website() {
    let p = place();
    let [maker, reviewer, other] = [1, 2, 3].map(|n| p.person(n));
    p.role(2, "reviewer");
    let (file, digest) = worker();
    p.post("/api/creator", &maker, &json!({"name": "mira"}));
    let first = package(&digest);
    let version = p.post("/api/submit", &maker, &first).1["version"].clone();
    p.ask("PUT", &format!("/api/file/{digest}"), &maker, &file);
    // Nothing is on the market yet, so there is no model to choose.
    assert_eq!(p.ask("GET", "/api/bases", "", b"").1, json!([]));
    let results = json!({"version": version, "digest": digest, "tests": first["tests"]});
    p.post("/api/checked", &reviewer, &results);
    let yes = json!({"version": version, "digest": digest, "good": true, "note": ""});
    assert_eq!(p.post("/api/review", &reviewer, &yes).0, 200);
    let bases = p.ask("GET", "/api/bases", "", b"").1;
    assert_eq!(bases.as_array().unwrap().len(), 1, "{bases}");
    assert_eq!(bases[0]["version"], version);

    p.post("/api/creator", &other, &json!({"name": "noor"}));
    let mut file = file;
    *file.last_mut().unwrap() ^= 1;
    let digest: String = Sha256::digest(&file)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut mine = json!({"name": "from-the-page", "digest": digest, "about": "Sorts tickets.",
                          "terms": "Free.", "base_from": 999});
    assert_eq!(p.post("/api/submit", &other, &mine).0, 404, "no such model");
    mine["base_from"] = bases[0]["version"].clone();
    mine["offer"] = json!({"kind": "personal", "price": 0, "days": null, "seats": 1});
    let (status, v) = p.post("/api/submit", &other, &mine);
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        p.ask("PUT", &format!("/api/file/{digest}"), &other, &file)
            .0,
        200
    );
    let work = p.ask("GET", "/api/me", &other, b"").1["work"][0].clone();
    assert_eq!(
        (&work["state"], &work["tests"]),
        (&json!("review"), &json!(null))
    );
    assert_eq!(work["base"]["name"], bases[0]["name"]);
    // It gets on the market like any other, with what the reviewer measured.
    let results = json!({"version": v["version"], "digest": digest, "tests": first["tests"]});
    assert_eq!(p.post("/api/checked", &reviewer, &results).0, 200);
    let yes = json!({"version": v["version"], "digest": digest, "good": true, "note": ""});
    assert_eq!(p.post("/api/review", &reviewer, &yes).0, 200);
    let listed = p.ask("GET", "/api/workers", "", b"").1;
    let it = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == "noor/from-the-page@v1");
    let it = it.expect("listed");
    assert_eq!(
        (&it["tests"], &it["checked"]),
        (&json!(null), &first["tests"])
    );
}

/// Bought on the page, fetched by the program, earned by the creator.
#[test]
fn a_paid_worker_is_fetched_by_the_buyers_program_and_earns_something() {
    let p = place();
    let [maker, reviewer, buyer] = [1, 2, 3].map(|n| p.person(n));
    p.role(2, "reviewer");
    let (file, digest) = worker();
    p.post("/api/creator", &maker, &json!({"name": "mira"}));
    let mut package = package(&digest);
    package["offer"] = json!({"kind": "personal", "price": 4_000_000, "days": 30, "seats": 1});
    let version = p.post("/api/submit", &maker, &package).1["version"].clone();
    p.ask("PUT", &format!("/api/file/{digest}"), &maker, &file);
    let results = json!({"version": version, "digest": digest, "tests": package["tests"]});
    p.post("/api/checked", &reviewer, &results);
    let yes = json!({"version": version, "digest": digest, "good": true, "note": ""});
    assert_eq!(p.post("/api/review", &reviewer, &yes).0, 200);

    let (_, l) = p.by_app(None, "POST", "/api/link/start", &json!({"name": "Mac"}));
    p.post("/api/link/allow", &buyer, &json!({"code": l["code"]}));
    let secret = json!({"secret": l["secret"]});
    let app = p.by_app(None, "POST", "/api/link/finish", &secret).1["app"].clone();
    let offer = p.ask("GET", "/api/workers", "", b"").1[0]["offers"][0].clone();
    assert_eq!(offer["price"], 4_000_000);
    let buy = json!({"offer": offer["id"], "price": 4_000_000, "renew": false, "key": "12345678"});
    assert_eq!(p.by_app(app.as_str(), "POST", "/api/buy", &buy).0, 403);
    assert_eq!(p.post("/api/buy", &buyer, &buy).0, 402, "no credit yet");

    // Credits come from the chain; here they are written into the books.
    let db = rusqlite::Connection::open(p.1.join("market.db")).unwrap();
    let id: i64 = db
        .query_row(
            "SELECT id FROM accounts WHERE wallet LIKE '0x03%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let to = format!("bought:{id}");
    let credit = market::ledger::usd(market::ledger::OUTSIDE, &to, 10_000_000);
    market::ledger::post(&db, "test", "test", NOW, &[credit]).unwrap();
    let (status, v) = p.post("/api/buy", &buyer, &buy);
    assert_eq!(status, 200, "{v}");
    let me = p.by_app(app.as_str(), "GET", "/api/me", &json!({})).1;
    assert_eq!(me["licences"][0]["digest"], digest);
    let url = format!("/api/file?licence={}", v["licence"]);
    assert_eq!(p.by_app(app.as_str(), "GET", &url, &json!({})).0, 200);
    let me = p.ask("GET", "/api/me", &maker, b"").1;
    assert_eq!(me["earned"]["waiting"], 3_600_000, "nine of ten parts");
}

#[test]
fn the_page_brings_everything_it_shows_from_here() {
    let all: Vec<&str> = PAGE.iter().map(|p| p.2).collect();
    let known = |path: &str| {
        PAGE.iter().any(|p| p.0 == path) || PICTURES.iter().any(|p| p.0 == path && !p.2.is_empty())
    };
    for part in all.join("\n").split(['"', '(', ')', '`']) {
        if [".css", ".js", ".svg", ".woff2", ".webp"]
            .iter()
            .any(|e| part.ends_with(e))
            && !part.contains('$')
        {
            assert!(part.starts_with('/') && known(part), "{part}");
        }
    }
    // The photographs that the script chooses from
    for name in ["hand", "walk", "work", "two", "person", "wave"] {
        assert!(PAGE[3].2.contains(&format!("[\"{name}\",")) && known(&format!("/{name}.webp")));
    }
}

/// Bought today: nothing before the last midnight, 500 tokens now
struct Holding;
impl Node for Holding {
    fn ask(&self, q: &ChainAsk) -> Result<Value> {
        let block = |n: i64| json!({"number": format!("0x{n:x}"), "timestamp": format!("0x{:x}", NOW + n - 100)});
        Ok(match q {
            ChainAsk::ChainNumber => json!("0x1237"),
            ChainAsk::Block("finalized") => block(110),
            ChainAsk::Block(n) => block(i64::from_str_radix(&n[2..], 16)?),
            ChainAsk::ReadAt(_, _, at) => {
                let tokens: u128 = if *at == "0x6e" { 500 } else { 0 };
                json!(format!("0x{:064x}", tokens * 10u128.pow(18)))
            }
            _ => anyhow::bail!("not expected"),
        })
    }
}

#[test]
fn a_program_may_look_at_the_level_but_not_claim() {
    let mut p = place();
    let me = p.person(1);
    let (_, l) = p.by_app(None, "POST", "/api/link/start", &json!({"name": "Mac"}));
    p.post("/api/link/allow", &me, &json!({"code": l["code"]}));
    let secret = json!({"secret": l["secret"]});
    let app = p.by_app(None, "POST", "/api/link/finish", &secret).1["app"].clone();
    let none = json!({});
    // Without a token nobody asks the chain.
    let (status, v) = p.by_app(app.as_str(), "GET", "/api/holder", &none);
    assert_eq!((status, &v["token"]), (200, &json!("")));

    let mut m = Market::open(&p.1).unwrap();
    let mut rules = m.policy().unwrap();
    rules.token = format!("0x{}", "aa".repeat(20));
    let level = |name: &str, tokens: i64| market::Level {
        name: name.into(),
        from: tokens * 1_000_000_000,
        daily_units: tokens,
    };
    rules.levels = vec![level("Holder", 100), level("Pro Holder", 1000)];
    m.set_policy(&rules, NOW).unwrap();
    p.0.node = Box::new(Holding);
    let (status, v) = p.by_app(app.as_str(), "GET", "/api/holder", &none);
    assert_eq!(status, 200, "{v}");
    let s = &v["standing"];
    assert_eq!(s["holds"], json!(500_000_000_000i64));
    assert_eq!(
        (&s["today"], &s["tomorrow"]["name"]),
        (&Value::Null, &json!("Holder"))
    );
    assert_eq!(s["next"]["name"], "Pro Holder");
    assert_eq!(v["pass"]["units"], 0, "looking gives nothing");
    assert_eq!(p.by_app(app.as_str(), "POST", "/api/claim", &none).0, 403);
    assert_eq!(p.by_app(None, "GET", "/api/holder", &none).0, 401);
    // Each look asks the chain, so they are few.
    let all: Vec<_> = (0..12)
        .map(|_| p.by_app(app.as_str(), "GET", "/api/holder", &none).0)
        .collect();
    assert_eq!((all[0], all[11]), (200, 429));
}

type Kept = Arc<Mutex<(u64, HashMap<String, Vec<u8>>)>>;

/// A place that keeps, like `cloudflare/src/index.js`
fn keeper() -> (String, Kept) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let at = format!("http://{}", server.server_addr());
    let all: Kept = Arc::default();
    let mine = all.clone();
    std::thread::spawn(move || {
        for mut r in server.incoming_requests() {
            let mut body = Vec::new();
            r.as_reader().read_to_end(&mut body).unwrap();
            let books = r.headers().iter().find(|h| h.field.equiv("X-Books"));
            let tables = books.map(|h| body.split_off(h.value.as_str().parse().unwrap()));
            let url = r.url().to_string();
            let (path, query) = url.split_once('?').unwrap_or((&url, ""));
            let name = path.rsplit('/').next().unwrap().to_string();
            let mut k = mine.lock().unwrap();
            let (status, out) = if *r.method() == tiny_http::Method::Put {
                if name == "books" && query != format!("after={}", k.0) {
                    (409, vec![])
                } else {
                    k.0 += u64::from(name == "books");
                    k.1.insert(name, body);
                    k.1.extend(tables.map(|t| ("tables".into(), t)));
                    (200, vec![])
                }
            } else if path == "/files" {
                let names: Vec<_> = k.1.keys().filter(|n| n.len() == 64).collect();
                (200, serde_json::to_vec(&names).unwrap())
            } else {
                k.1.get(&name).map_or((404, vec![]), |b| (200, b.clone()))
            };
            let version = tiny_http::Header::from_bytes("X-Version", k.0.to_string()).unwrap();
            let out = tiny_http::Response::from_data(out)
                .with_status_code(status)
                .with_header(version);
            let _ = r.respond(out);
        }
    });
    (at, all)
}

#[test]
fn an_emptied_server_continues_where_it_was() {
    let (at, all) = keeper();
    let mut p = place();
    let rules = Market::open(&p.1).unwrap().policy().unwrap();
    let start = |rules: Option<&Policy>| {
        let home = std::env::temp_dir().join(format!("langrad-kept-{}", random().unwrap()));
        let keep = Keep::fetch(&at, &home).unwrap();
        let mut m = Market::open(&home).unwrap();
        if let Some(r) = rules {
            m.set_policy(r, NOW).unwrap();
        }
        let app = App::new(&home, Box::new(Silent), Some(keep));
        app.kept().unwrap();
        Place(app, home)
    };
    std::fs::remove_dir_all(&p.1).unwrap();
    p = start(Some(&rules));
    assert_eq!(all.lock().unwrap().0, 1);

    let me = p.person(1);
    p.post("/api/creator", &me, &json!({"name": "mira"}));
    let (file, digest) = worker();
    let (_, l) = p.by_app(None, "POST", "/api/link/start", &json!({"name": "Mac"}));
    p.post("/api/link/allow", &me, &json!({"code": l["code"]}));
    let secret = json!({"secret": l["secret"]});
    let app = p.by_app(None, "POST", "/api/link/finish", &secret).1["app"].clone();
    let (status, v) = p.by_app(app.as_str(), "POST", "/api/submit", &package(&digest));
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        p.ask("PUT", &format!("/api/file/{digest}"), &me, &file).0,
        200
    );
    p.0.kept().unwrap();
    let states = all.lock().unwrap().0;
    let tables = all.lock().unwrap().1["tables"].clone();
    let t: serde_json::Value = serde_json::from_slice(&tables).unwrap();
    assert_eq!(t["creators"]["rows"][0][1], "mira");
    assert_eq!(t["versions"]["rows"].as_array().unwrap().len(), 1);
    assert_eq!(t["apps"]["rows"].as_array().unwrap().len(), 1);
    assert!(!String::from_utf8(tables).unwrap().contains("secret"));
    assert!(t.get("links").is_none() && t.get("challenges").is_none());
    // Looking changes nothing, so nothing is kept again.
    p.by_app(app.as_str(), "GET", "/api/me", &json!({}));
    p.0.kept().unwrap();
    assert_eq!(all.lock().unwrap().0, states);

    // The disk is gone; the person, the worker and the file are not.
    let old = std::mem::replace(&mut p, start(None));
    let (status, v) = p.by_app(app.as_str(), "GET", "/api/me", &json!({}));
    assert_eq!((status, &v["creator"]), (200, &json!("mira")), "{v}");
    assert_eq!(v["uploaded"], json!([true]));
    let path = files::path(&p.1, &digest).unwrap();
    assert!(!path.exists());
    p.0.keep.as_ref().unwrap().bring(&digest, &path).unwrap();
    assert_eq!(std::fs::read(path).unwrap(), file);

    // The old one still runs and writes: it is refused and must end.
    old.person(2);
    assert!(old.0.kept().unwrap_err().to_string().contains("409"));
}
