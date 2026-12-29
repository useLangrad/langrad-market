use super::*;
use chain::node::Ask as ChainAsk;
use market::{Policy, Shares};
use sha2::{Digest, Sha256};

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
    Place(App::new(&home, Box::new(Silent)), home)
}

impl Place {
    fn ask(&self, method: &str, url: &str, cookie: &str, mut body: &[u8]) -> (u16, Value) {
        let a = self.0.answer(
            &mut Ask {
                method,
                url,
                origin: Some(SITE),
                cookie: Some(cookie),
                from: cookie,
                body: &mut body,
            },
            NOW,
        );
        let v = match a.body {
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
    let package = json!({"name": "rust", "digest": digest, "about": "Rust <b>", "terms": "any"});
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
