//! All prices, levels and shares here are made up for tests.

use crate::package::Tests;
use crate::{
    Level, Market, Policy, Refused, Shares,
    catalog::{Kind, Package},
    ledger::{self, TOKEN, USD},
    pass::{DAY, Held, address_of, signer},
    pay::{Outcome, Price, Seen},
};
use k256::ecdsa::SigningKey;
use sha3::{Digest, Keccak256};
use std::{fmt::Debug, path::PathBuf};

const NOW: i64 = 1_798_502_400 + 3600; // 01:00 UTC
const T: &str = "0x1111111111111111111111111111111111111111";
const C: &str = "0x2222222222222222222222222222222222222222";
const HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HASH2: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const ONE: i64 = 1_000_000_000;

fn shares(creator: i64, compute: i64, langrad: i64, fund: i64) -> Shares {
    Shares {
        creator,
        compute,
        langrad,
        fund,
    }
}

fn rules() -> Policy {
    let level = |name: &str, from, daily_units| Level {
        name: name.into(),
        from: from * ONE,
        daily_units,
    };
    Policy {
        site: "test.invalid".into(),
        chain: 31337,
        token: T.into(),
        checkout: C.into(),
        payouts: C.into(),
        unit: 10,
        levels: vec![
            level("Holder", 100, 10_000),
            level("Pro Holder", 1000, 50_000),
            level("Elite Holder", 10_000, 200_000),
        ],
        paid: shares(50, 30, 15, 5),
        sponsored: shares(5, 4, 0, 0),
        sale: shares(90, 0, 10, 0),
        hold: 7 * DAY,
        least_payout: 1000,
        review: 3 * DAY,
        quote: 600,
        fresh: 300,
    }
}

fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32].into()).unwrap()
}

fn wallet(n: u8) -> String {
    address_of(key(n).verifying_key())
}

fn sign(n: u8, text: &str) -> String {
    let hash = Keccak256::digest(format!(
        "\x19Ethereum Signed Message:\n{}{text}",
        text.len()
    ));
    let (s, id) = key(n).sign_prehash_recoverable(&hash).unwrap();
    let hex: String = s.to_bytes().iter().map(|b| format!("{b:02x}")).collect();
    format!("0x{hex}{:02x}", id.to_byte() + 27)
}

fn code<T: Debug>(r: anyhow::Result<T>) -> &'static str {
    r.unwrap_err().downcast::<Refused>().unwrap().code
}

fn held(tokens: i64) -> Held {
    Held {
        chain: 31337,
        token: T.into(),
        at_midnight: tokens * ONE,
        now: tokens * ONE,
        block: 1,
        seen: NOW,
    }
}

struct World {
    m: Market,
    home: PathBuf,
    /// A version offered by `maker`
    v: i64,
    maker: i64,
    user: i64,
    computer: i64,
    /// Reviewer, arbiter and first payer; second payer
    boss: i64,
    boss2: i64,
}

fn join(m: &mut Market, n: u8) -> i64 {
    let text = m.challenge(&wallet(n), NOW).unwrap();
    m.sign_in(&text, &sign(n, &text), NOW).unwrap()
}

fn base() -> serde_json::Value {
    serde_json::json!({
        "name": "qwen3-0.6b", "license": "Apache-2.0", "revision": "main",
        "source": "https://huggingface.co/Qwen/Qwen3-0.6B/resolve",
        "files": [{"path": "config.json", "size": 10, "sha256": HASH}],
    })
}

fn measured(after: i64) -> Tests {
    Tests {
        suite: "general-1".into(),
        total: 25,
        before: 18,
        after,
    }
}

fn package(name: &str) -> Package {
    Package {
        name: name.into(),
        digest: HASH.into(),
        about: "Repairs Rust".into(),
        terms: "test terms".into(),
        base: base(),
        tests: Some(measured(18)),
        read: 2500,
        write: 5000,
        sponsored: true,
    }
}

fn world(name: &str) -> World {
    let home = std::env::temp_dir().join(format!("langrad-market-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let mut m = Market::open(&home).unwrap();
    m.set_policy(&rules(), NOW).unwrap();
    let [maker, user, computer, boss, boss2] = [1, 2, 3, 4, 5].map(|n| join(&mut m, n));
    for role in ["reviewer", "arbiter", "payer"] {
        m.give_role(boss, role).unwrap();
    }
    m.give_role(boss2, "payer").unwrap();
    m.become_creator(maker, "maker").unwrap();
    let v = m.submit(maker, &package("rust-expert"), NOW).unwrap();
    m.checked(boss, v, HASH, &measured(18)).unwrap();
    m.review(boss, v, HASH, true, "").unwrap();
    World {
        m,
        home,
        v,
        maker,
        user,
        computer,
        boss,
        boss2,
    }
}

impl World {
    /// Bought credits, through a real quote and payment
    fn credit(&mut self, account: i64, n: u8, dollars: i64) {
        let q = self.m.quote(account, dollars, &price(), NOW).unwrap();
        let s = seen(&q.id, n, q.tokens, &format!("0xcredit{}", q.id));
        assert!(matches!(
            self.m.payment(&s, NOW).unwrap(),
            Outcome::Credited { .. }
        ));
    }

    fn done(self) {
        self.m.audit().unwrap();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

/// 25 cents for one token
fn price() -> Price {
    Price {
        usd: 250_000,
        tokens: ONE,
        seen: NOW,
        from: "test".into(),
    }
}

fn seen(order: &str, payer: u8, tokens: i64, tx: &str) -> Seen {
    Seen {
        chain: 31337,
        contract: C.into(),
        token: T.into(),
        tx: tx.into(),
        place: 0,
        order: order.into(),
        payer: wallet(payer),
        amount: tokens as u128 * 1_000_000_000,
        at: NOW,
        last: true,
    }
}

#[test]
fn a_known_wallet_signature() {
    assert_eq!(code(signer("hello", "0x00")), "denied");
    // Made with another program (cast) and the test key 0x0909…09
    let other = "0xb4d20d011708e966e4526d494c1839e1f5a5156dff9c2d51315f9fc91cc8299f616f63042c5429eb038dfc386bcb10311394828e35efedfd26256953b0debcfe1b";
    assert_eq!(
        signer("Sign in", other).unwrap(),
        "0x58da990a8f4a3a6ca7cb6315d68a140105917352"
    );
    let text = "Sign in";
    assert_eq!(signer(text, &sign(9, text)).unwrap(), wallet(9));
    assert_ne!(signer("Sign on", &sign(9, text)).ok(), Some(wallet(9)));
}

#[test]
fn signing_in_works_once() {
    let mut w = world("sign");
    let text = w.m.challenge(&wallet(7), NOW).unwrap();
    assert!(text.contains("test.invalid") && text.contains("Chain ID: 31337"));
    // Another key, another text, too late, and a second time
    assert_eq!(code(w.m.sign_in(&text, &sign(8, &text), NOW)), "denied");
    let other = text.replace("31337", "1");
    assert_eq!(code(w.m.sign_in(&other, &sign(7, &other), NOW)), "denied");
    assert_eq!(
        code(w.m.sign_in(&text, &sign(7, &text), NOW + 301)),
        "denied"
    );
    let id = w.m.sign_in(&text, &sign(7, &text), NOW).unwrap();
    assert_eq!(code(w.m.sign_in(&text, &sign(7, &text), NOW)), "denied");
    assert_eq!(join(&mut w.m, 7), id, "the same wallet is the same account");
    w.done();
}

/// The rules of the live market today: one level, and its units not set yet.
#[test]
fn a_level_without_units_needs_no_fund() {
    let mut w = world("level-alone");
    let mut p = rules();
    p.levels = vec![crate::Level {
        name: "Holder".into(),
        from: 100 * ONE,
        daily_units: 0,
    }];
    w.m.set_policy(&p, NOW).unwrap();
    assert_eq!(w.m.balance("fund", USD).unwrap(), 0);
    let s = w.m.standing(&held(100)).unwrap();
    assert_eq!(s.today.map(|l| l.name), Some("Holder".into()));
    assert!(s.next.is_none(), "there is no higher level");
    let got = w.m.claim(w.user, &held(100), NOW).unwrap();
    assert_eq!((&*got.level, got.units, got.left), ("Holder", 0, 0));
    assert_eq!(w.m.claim(w.user, &held(99), NOW).unwrap().level, "Holder");
    assert_eq!(w.m.standing(&held(99)).unwrap().today, None);
    w.done();
}

#[test]
fn levels_and_daily_units() {
    let mut w = world("levels");
    w.m.add_to_fund("start", 100_000_000, false, NOW).unwrap();
    let mut h = held(100);
    h.now -= 1;
    assert_eq!(w.m.claim(w.user, &h, NOW).unwrap().level, "Free");
    // Bought today, or borrowed since midnight: counts from tomorrow
    h = held(100);
    h.at_midnight = 0;
    let s = w.m.standing(&h).unwrap();
    assert_eq!(s.today, None);
    assert_eq!(s.tomorrow.map(|l| l.from), Some(100 * ONE));
    assert!(s.next.is_some_and(|l| l.from > 100 * ONE));
    assert_eq!(w.m.claim(w.user, &h, NOW).unwrap().units, 0);
    for (change, why) in [(0, "denied"), (1, "denied"), (2, "stale")] {
        let mut h = held(100);
        match change {
            0 => h.chain = 1,
            1 => h.token = C.into(),
            _ => h.seen = NOW - 301,
        }
        assert_eq!(code(w.m.claim(w.user, &h, NOW)), why);
    }
    let p = w.m.claim(w.user, &held(100), NOW).unwrap();
    assert_eq!((&*p.level, p.units, p.left), ("Holder", 10_000, 10_000));
    assert_eq!(
        w.m.claim(w.user, &held(100), NOW).unwrap(),
        p,
        "twice gives nothing more"
    );
    assert_eq!(w.m.balance("fund", USD).unwrap(), 100_000_000 - 100_000);
    let p = w.m.claim(w.user, &held(1000), NOW).unwrap();
    assert_eq!((p.units, p.left), (50_000, 50_000));
    // Selling later that day takes nothing that was promised.
    assert_eq!(w.m.claim(w.user, &held(0), NOW).unwrap().units, 50_000);
    // The next day everything unused is the fund's again.
    let p = w.m.pass(w.user, NOW + DAY).unwrap();
    assert_eq!((&*p.level, p.left), ("Free", 0));
    w.m.close_days(NOW + DAY).unwrap();
    assert_eq!(w.m.balance("fund", USD).unwrap(), 100_000_000);
    w.done();
}

#[test]
fn an_empty_fund_promises_nothing() {
    let mut w = world("empty");
    w.m.add_to_fund("start", 150_000, false, NOW).unwrap();
    w.m.claim(w.user, &held(100), NOW).unwrap();
    assert_eq!(code(w.m.claim(w.computer, &held(100), NOW)), "limit");
    assert_eq!(w.m.pass(w.computer, NOW).unwrap().units, 0);
    // What was promised before is still there.
    let r =
        w.m.reserve("request-1", w.user, w.v, w.computer, 10_000, 0, NOW)
            .unwrap();
    assert_eq!(r.reserved, 10_000);
    w.done();
}

#[test]
fn an_included_call() {
    let mut w = world("included");
    w.m.add_to_fund("start", 1_000_000, false, NOW).unwrap();
    w.m.claim(w.user, &held(100), NOW).unwrap();
    w.m.reserve("request-1", w.user, w.v, w.computer, 1200, 0, NOW)
        .unwrap();
    let p = w.m.pass(w.user, NOW).unwrap();
    assert_eq!((p.left, p.reserved, p.used), (8800, 1200, 0));
    let r = w.m.settle("request-1", 900, NOW).unwrap();
    assert_eq!((r.used, r.included, r.charged), (900, 900, 0));
    assert_eq!(r.version, "maker/rust-expert@v1");
    let p = w.m.pass(w.user, NOW).unwrap();
    assert_eq!((p.left, p.reserved, p.used, p.bought), (9100, 0, 900, 0));
    assert_eq!(
        w.m.balance(&format!("creator:{}", w.maker), USD).unwrap(),
        5000
    );
    assert_eq!(
        w.m.balance(&format!("compute:{}", w.computer), USD)
            .unwrap(),
        4000
    );
    // The report comes again, twice; then a false one.
    for _ in 0..2 {
        assert_eq!(w.m.settle("request-1", 900, NOW + 5).unwrap(), r);
    }
    assert_eq!(code(w.m.settle("request-1", 901, NOW)), "conflict");
    assert_eq!(w.m.earned(w.maker, NOW).unwrap().waiting, 5000);
    assert_eq!(w.m.earned(w.maker, NOW).unwrap().sponsored, 5000);
    w.done();
}

#[test]
fn a_paid_call_and_paying_it_back() {
    let mut w = world("paid");
    w.credit(w.user, 2, 1_500_000);
    // Paying was not allowed, or not for so much.
    for allowed in [0, 999_999] {
        assert_eq!(
            code(w.m.reserve("request-1", w.user, w.v, w.computer, 100_000, allowed, NOW)),
            "limit"
        );
    }
    w.m.reserve(
        "request-1",
        w.user,
        w.v,
        w.computer,
        100_000,
        1_000_000,
        NOW,
    )
    .unwrap();
    assert_eq!(
        w.m.settle("request-1", 100_000, NOW).unwrap().charged,
        1_000_000
    );
    let all = |w: &World| {
        [
            format!("creator:{}", w.maker),
            format!("compute:{}", w.computer),
            "later:langrad".into(),
            "later:fund".into(),
            format!("bought:{}", w.user),
        ]
        .map(|a| w.m.balance(&a, USD).unwrap())
    };
    assert_eq!(all(&w), [500_000, 300_000, 150_000, 50_000, 500_000]);
    let source = "request-1:paid";
    assert_eq!(code(w.m.dispute(w.maker, source, NOW)), "conflict");
    assert_eq!(code(w.m.dispute(w.user, source, NOW + 7 * DAY)), "conflict");
    assert_eq!(code(w.m.decide(w.boss, source, true, NOW)), "conflict");
    w.m.dispute(w.user, source, NOW).unwrap();
    assert_eq!(code(w.m.decide(w.user, source, true, NOW)), "denied");
    w.m.decide(w.boss, source, true, NOW).unwrap();
    assert_eq!(all(&w), [0, 0, 0, 0, 1_500_000]);
    assert_eq!(code(w.m.decide(w.boss, source, true, NOW)), "conflict");
    assert_eq!(w.m.earned(w.maker, NOW).unwrap().reversed, 500_000);
    w.done();
}

#[test]
fn a_buyer_is_paid_back_although_the_fund_is_empty() {
    let mut w = world("back");
    w.credit(w.user, 2, 2_000_000);
    for id in ["request-1", "request-2"] {
        w.m.reserve(id, w.user, w.v, w.computer, 100_000, 1_000_000, NOW)
            .unwrap();
        w.m.settle(id, 100_000, NOW).unwrap();
    }
    assert_eq!(code(w.m.add_to_fund("a", 1, true, NOW)), "limit");
    assert_eq!(code(w.m.claim(w.user, &held(100), NOW)), "limit");
    w.m.dispute(w.user, "request-1:paid", NOW).unwrap();
    let later = NOW + 7 * DAY;
    for _ in 0..2 {
        w.m.close_days(later).unwrap();
    }
    let get = |w: &World, a: &str| w.m.balance(a, USD).unwrap();
    assert_eq!((get(&w, "fund"), get(&w, "langrad")), (50_000, 150_000));
    w.m.decide(w.boss, "request-1:paid", true, later).unwrap();
    w.m.close_days(later).unwrap();
    assert_eq!((get(&w, "later:fund"), get(&w, "later:langrad")), (0, 0));
    assert_eq!(w.m.pass(w.user, later).unwrap().bought, 1_000_000);
    w.done();
}

#[test]
fn two_clients_race_for_the_last_units() {
    let mut w = world("race");
    w.m.add_to_fund("start", 100_000, false, NOW).unwrap();
    w.m.claim(w.user, &held(100), NOW).unwrap();
    w.m.reserve("request-0", w.user, w.v, w.computer, 9000, 0, NOW)
        .unwrap();
    let results: Vec<_> = std::thread::scope(|s| {
        let runs: Vec<_> = (1..=2)
            .map(|i| {
                let (home, user, v, computer) = (&w.home, w.user, w.v, w.computer);
                s.spawn(move || {
                    Market::open(home).unwrap().reserve(
                        &format!("request-{i}"),
                        user,
                        v,
                        computer,
                        700,
                        0,
                        NOW,
                    )
                })
            })
            .collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(w.m.pass(w.user, NOW).unwrap().left, 300);
    w.done();
}

#[test]
fn a_call_over_midnight_and_a_crash() {
    let mut w = world("midnight");
    w.m.add_to_fund("start", 100_000, false, NOW).unwrap();
    w.m.claim(w.user, &held(100), NOW).unwrap();
    w.m.reserve("request-1", w.user, w.v, w.computer, 1000, 0, NOW)
        .unwrap();
    // The program ends here. The next day it is found and settled.
    let mut m = Market::open(&w.home).unwrap();
    let tomorrow = NOW + DAY;
    m.close_days(tomorrow).unwrap();
    assert_eq!(m.unfinished(tomorrow).unwrap(), ["request-1"]);
    m.settle("request-1", 400, tomorrow).unwrap();
    assert_eq!(m.balance("fund", USD).unwrap(), 100_000 - 4000);
    assert_eq!(m.pass(w.user, tomorrow).unwrap().left, 0);
    assert!(m.unfinished(tomorrow).unwrap().is_empty());
    w.done();
}

#[test]
fn nobody_earns_from_themselves() {
    let mut w = world("self");
    w.m.add_to_fund("start", 1_000_000, false, NOW).unwrap();
    w.m.claim(w.maker, &held(100), NOW).unwrap();
    assert_eq!(
        code(w.m.reserve("request-1", w.maker, w.v, w.computer, 10, 0, NOW)),
        "denied"
    );
    // The fund does not pay people for running their own requests.
    w.m.claim(w.user, &held(100), NOW).unwrap();
    assert_eq!(
        code(w.m.reserve("request-2", w.user, w.v, w.user, 10, 0, NOW)),
        "limit"
    );
    let offer = w.m.offer(w.maker, w.v, Kind::Personal, 0, None, 1).unwrap();
    assert_eq!(code(w.m.buy(w.maker, offer, 0, false, "a", NOW)), "denied");
    assert_eq!(code(w.m.ask(w.maker, w.v, HASH)), "denied");
    w.done();
}

#[test]
fn versions_reviews_and_blocking() {
    let mut w = world("versions");
    let two = w.m.submit(w.maker, &package("rust-expert"), NOW).unwrap();
    assert_eq!(
        w.m.search("rust").unwrap().len(),
        1,
        "not offered before a review"
    );
    assert_eq!(code(w.m.review(w.user, two, HASH, true, "")), "denied");
    // Nobody can allow what no reviewer has tested.
    assert_eq!(code(w.m.review(w.boss, two, HASH, true, "")), "conflict");
    let found = measured(17);
    assert_eq!(code(w.m.checked(w.user, two, HASH, &found)), "denied");
    assert_eq!(code(w.m.checked(w.boss, two, HASH2, &found)), "conflict");
    assert_eq!(
        code(w.m.checked(w.boss, two, HASH, &measured(26))),
        "invalid"
    );
    w.m.checked(w.boss, two, HASH, &found).unwrap();
    // A price can wait with it, and nobody can buy before the review.
    let early = w.m.offer(w.maker, two, Kind::Personal, 0, None, 1).unwrap();
    assert_eq!(
        code(w.m.buy(w.user, early, 0, false, "early-key", NOW)),
        "denied"
    );
    assert_eq!(code(w.m.review(w.boss, two, HASH2, true, "")), "conflict");
    w.m.give_role(w.maker, "reviewer").unwrap();
    assert_eq!(code(w.m.review(w.maker, two, HASH, true, "")), "denied");
    w.m.review(w.boss, two, HASH, true, "").unwrap();
    let ids: Vec<_> =
        w.m.search("rust")
            .unwrap()
            .into_iter()
            .map(|x| x.id)
            .collect();
    assert_eq!(ids, ["maker/rust-expert@v2", "maker/rust-expert@v1"]);
    let seen = w.m.search("rust").unwrap().remove(0);
    assert_eq!(
        (seen.tests, seen.checked),
        (Some(measured(18)), Some(found))
    );
    assert_eq!(seen.base["license"], "Apache-2.0");
    assert_eq!(w.m.base_of(None, two).unwrap(), base());
    assert!(w.m.search("%").unwrap().is_empty());
    assert_eq!(code(w.m.become_creator(w.user, "maker")), "conflict");
    assert_eq!(code(w.m.become_creator(w.user, "Maker!")), "invalid");
    // The first version is used, then found to be dangerous.
    w.credit(w.user, 2, 1_000_000);
    w.m.reserve("request-1", w.user, w.v, w.computer, 10, 100, NOW)
        .unwrap();
    w.m.settle("request-1", 10, NOW).unwrap();
    w.m.block(w.boss, w.v, "reads files it should not").unwrap();
    assert_eq!(
        code(w.m.reserve("request-2", w.user, w.v, w.computer, 10, 100, NOW)),
        "denied"
    );
    assert_eq!(
        w.m.receipts(w.user).unwrap()[0].version,
        "maker/rust-expert@v1"
    );
    assert_eq!(code(w.m.withdraw(w.user, two)), "missing");
    w.done();
}

#[test]
fn licences() {
    let mut w = world("licences");
    w.credit(w.user, 2, 10_000_000);
    let api =
        w.m.offer(w.maker, w.v, Kind::Api, 1_000_000, Some(30), 1)
            .unwrap();
    let own =
        w.m.offer(w.maker, w.v, Kind::Commercial, 2_000_000, None, 2)
            .unwrap();
    assert_eq!(code(w.m.buy(w.user, api, 1, true, "a", NOW)), "conflict");
    let rent = w.m.buy(w.user, api, 1_000_000, true, "a", NOW).unwrap();
    assert_eq!(
        w.m.buy(w.user, api, 1_000_000, true, "a", NOW).unwrap(),
        rent,
        "bought once"
    );
    assert_eq!(
        code(w.m.buy(w.user, own, 2_000_000, true, "a", NOW)),
        "conflict"
    );
    let bought = w.m.buy(w.user, own, 2_000_000, false, "b", NOW).unwrap();
    assert_eq!(
        w.m.balance(&format!("bought:{}", w.user), USD).unwrap(),
        7_000_000
    );
    assert_eq!(
        w.m.balance(&format!("creator:{}", w.maker), USD).unwrap(),
        2_700_000
    );

    w.m.may_use(rent, w.user, "anna", false, NOW).unwrap();
    w.m.may_use(rent, w.user, "anna", false, NOW).unwrap();
    assert_eq!(code(w.m.may_use(rent, w.user, "ben", false, NOW)), "limit");
    assert_eq!(code(w.m.may_use(rent, w.user, "anna", true, NOW)), "denied");
    assert_eq!(
        code(w.m.may_use(rent, w.computer, "anna", false, NOW)),
        "missing"
    );
    // It ends, is renewed once, and then not any more.
    let end = NOW + 30 * DAY;
    assert_eq!(code(w.m.may_use(rent, w.user, "anna", false, end)), "ended");
    assert_eq!(w.m.renew(end).unwrap(), 1);
    assert_eq!(w.m.renew(end).unwrap(), 0);
    w.m.may_use(rent, w.user, "anna", false, end).unwrap();
    w.m.stop_renewal(w.user, rent).unwrap();
    assert_eq!(w.m.renew(end + 30 * DAY).unwrap(), 0);
    assert_eq!(
        w.m.balance(&format!("bought:{}", w.user), USD).unwrap(),
        6_000_000
    );
    // For ever means also after the creator stops offering it.
    w.m.withdraw(w.maker, w.v).unwrap();
    w.m.may_use(bought, w.user, "anna", true, end * 2).unwrap();
    assert_eq!(
        code(w.m.buy(w.computer, own, 2_000_000, false, "c", NOW)),
        "denied"
    );
    // Paid back: no more use.
    let source = format!("licence:{bought}:1");
    w.m.dispute(w.user, &source, NOW).unwrap();
    w.m.decide(w.boss, &source, true, NOW).unwrap();
    assert_eq!(
        code(w.m.may_use(bought, w.user, "anna", true, NOW)),
        "ended"
    );
    assert_eq!(
        w.m.balance(&format!("bought:{}", w.user), USD).unwrap(),
        8_000_000
    );
    w.done();
}

#[test]
fn a_renewal_without_credit_just_ends() {
    let mut w = world("norenew");
    w.credit(w.user, 2, 1_000_000);
    let offer =
        w.m.offer(w.maker, w.v, Kind::Api, 1_000_000, Some(1), 1)
            .unwrap();
    let rent = w.m.buy(w.user, offer, 1_000_000, true, "a", NOW).unwrap();
    assert_eq!(w.m.renew(NOW + DAY).unwrap(), 0);
    assert_eq!(
        code(w.m.may_use(rent, w.user, "anna", false, NOW + DAY)),
        "ended"
    );
    w.done();
}

#[test]
fn payments_are_credited_once_and_only_when_right() {
    let mut w = world("payments");
    let old = Price {
        seen: NOW - 301,
        ..price()
    };
    assert_eq!(code(w.m.quote(w.user, 1_000_000, &old, NOW)), "stale");
    let third = Price {
        usd: 300_000,
        ..price()
    };
    // 1 dollar at 30 cents is 3.333… tokens; rounded up, never down
    assert_eq!(
        w.m.quote(w.user, 1_000_000, &third, NOW).unwrap().tokens,
        3_333_333_334
    );
    let q = w.m.quote(w.user, 1_000_000, &price(), NOW).unwrap();
    assert_eq!((q.tokens, q.id.len()), (4 * ONE, 66));
    let good = seen(&q.id, 2, q.tokens, "0xaa");
    assert_eq!(
        code(w.m.payment(
            &Seen {
                last: false,
                ..good.clone()
            },
            NOW
        )),
        "wait"
    );
    for fake in [
        Seen {
            contract: T.into(),
            ..good.clone()
        },
        Seen {
            token: C.into(),
            ..good.clone()
        },
        Seen {
            chain: 1,
            ..good.clone()
        },
    ] {
        assert_eq!(code(w.m.payment(&fake, NOW)), "denied");
    }
    for (tx, s, why) in [
        (
            "0x1",
            Seen {
                payer: wallet(3),
                ..good.clone()
            },
            "paid from another wallet",
        ),
        (
            "0x2",
            Seen {
                amount: good.amount - 1,
                ..good.clone()
            },
            "wrong amount",
        ),
        (
            "0x3",
            Seen {
                amount: good.amount + 1,
                ..good.clone()
            },
            "wrong amount",
        ),
        (
            "0x4",
            Seen {
                at: NOW + 601,
                ..good.clone()
            },
            "paid after the quote ended",
        ),
        (
            "0x5",
            Seen {
                order: "0x00".into(),
                ..good.clone()
            },
            "unknown order",
        ),
    ] {
        let s = Seen { tx: tx.into(), ..s };
        assert_eq!(w.m.payment(&s, NOW).unwrap(), Outcome::Problem(why.into()));
    }
    assert_eq!(w.m.pass(w.user, NOW).unwrap().bought, 0);
    let yes = Outcome::Credited {
        account: w.user,
        usd: 1_000_000,
    };
    assert_eq!(w.m.payment(&good, NOW).unwrap(), yes);
    assert_eq!(
        w.m.payment(
            &Seen {
                tx: "0xAA".into(),
                ..good.clone()
            },
            NOW
        )
        .unwrap(),
        yes
    );
    assert_eq!(w.m.pass(w.user, NOW).unwrap().bought, 1_000_000);
    let again = Seen {
        tx: "0xbb".into(),
        ..good
    };
    assert_eq!(
        w.m.payment(&again, NOW).unwrap(),
        Outcome::Problem("this order was already paid".into())
    );
    assert_eq!(w.m.pass(w.user, NOW).unwrap().bought, 1_000_000);
    assert_eq!(w.m.balance("treasury", TOKEN).unwrap(), 4 * ONE);
    w.done();
}

#[test]
fn payouts_leave_once() {
    let mut w = world("payouts");
    w.credit(w.user, 2, 2_000_000);
    w.m.reserve(
        "request-1",
        w.user,
        w.v,
        w.computer,
        100_000,
        1_000_000,
        NOW,
    )
    .unwrap();
    w.m.settle("request-1", 100_000, NOW).unwrap();
    assert_eq!(
        w.m.propose_payout(w.boss, &price(), NOW).unwrap(),
        None,
        "still waiting"
    );
    let then = NOW + 7 * DAY;
    let now = Price {
        seen: then,
        ..price()
    };
    assert_eq!(code(w.m.propose_payout(w.user, &now, then)), "denied");
    let id = w.m.propose_payout(w.boss, &now, then).unwrap().unwrap();
    assert_eq!(
        w.m.propose_payout(w.boss, &now, then).unwrap(),
        None,
        "nothing is in two batches"
    );
    let lines = w.m.payout_lines(id).unwrap();
    assert_eq!(
        lines.iter().map(|l| (l.usd, l.tokens)).collect::<Vec<_>>(),
        [(500_000, 2 * ONE), (300_000, 1_200_000_000)]
    );
    assert_eq!(lines[0].wallet, wallet(1));
    assert_eq!(code(w.m.payout_calls(id)), "conflict");
    assert_eq!(code(w.m.approve_payout(w.boss, id)), "denied");
    w.m.approve_payout(w.boss2, id).unwrap();
    let calls = w.m.payout_calls(id).unwrap();
    assert_eq!(
        w.m.payout_calls(id).unwrap(),
        calls,
        "asking again gives the same"
    );
    // It can be paid on the chain any time now, so our books cannot cancel it.
    assert_eq!(code(w.m.cancel_payout(w.boss, id, then)), "conflict");
    assert!(
        w.m.payout_done(id, "0x2", 1, then).is_err(),
        "another amount"
    );
    assert_eq!(w.m.earned(w.maker, then).unwrap().on_the_way, 500_000);
    for _ in 0..2 {
        w.m.payout_done(id, "0x2", 3_200_000_000, then).unwrap();
    }
    assert!(w.m.payout_stopped(id, then).is_err());
    assert_eq!(code(w.m.payout_calls(id)), "conflict");
    assert_eq!(w.m.earned(w.maker, then).unwrap().paid, 500_000);
    let out = w.m.public_payouts().unwrap();
    assert_eq!(
        (&*out[0].tx, out[0].usd, out[0].tokens),
        ("0x2", 800_000, 3_200_000_000)
    );
    assert_eq!(
        w.m.balance("treasury", TOKEN).unwrap(),
        8 * ONE - 3_200_000_000
    );
    w.done();
}

#[test]
fn a_cancelled_payout_can_be_paid_later() {
    let mut w = world("cancel");
    w.credit(w.user, 2, 2_000_000);
    w.m.reserve(
        "request-1",
        w.user,
        w.v,
        w.computer,
        100_000,
        1_000_000,
        NOW,
    )
    .unwrap();
    w.m.settle("request-1", 100_000, NOW).unwrap();
    let then = NOW + 7 * DAY;
    let now = Price {
        seen: then,
        ..price()
    };
    let a = w.m.propose_payout(w.boss, &now, then).unwrap().unwrap();
    w.m.cancel_payout(w.boss, a, then).unwrap();
    assert_eq!(w.m.earned(w.maker, then).unwrap().ready, 500_000);
    let b = w.m.propose_payout(w.boss, &now, then).unwrap().unwrap();
    assert_ne!(a, b);
    assert_eq!(w.m.payout_lines(b).unwrap().len(), 2);
    w.done();
}

fn quoted(w: &mut World, price: i64) -> i64 {
    let id = w.m.ask(w.user, w.v, HASH).unwrap();
    w.m.answer(w.maker, id, price, NOW + 600, 3600).unwrap();
    id
}

#[test]
fn hiring_pays_once() {
    let mut w = world("hire");
    w.credit(w.user, 2, 5_000_000);
    let id = quoted(&mut w, 1_000_000);
    assert_eq!(
        code(w.m.approve(w.user, id, HASH2, 1_000_000, None, NOW)),
        "conflict"
    );
    assert_eq!(
        code(w.m.approve(w.user, id, HASH, 999_999, None, NOW)),
        "conflict"
    );
    assert_eq!(
        code(w.m.approve(w.computer, id, HASH, 1_000_000, None, NOW)),
        "missing"
    );
    assert_eq!(
        code(w.m.approve(w.user, id, HASH, 1_000_000, None, NOW + 601)),
        "stale"
    );
    w.m.approve(w.user, id, HASH, 1_000_000, None, NOW).unwrap();
    assert_eq!(
        code(w.m.approve(w.user, id, HASH, 1_000_000, None, NOW)),
        "conflict"
    );
    w.m.deliver(w.maker, id, HASH2, NOW + 10).unwrap();
    w.m.deliver(w.maker, id, HASH2, NOW + 11).unwrap();
    w.m.accept(w.user, id, NOW + 20).unwrap();
    assert_eq!(code(w.m.accept(w.user, id, NOW + 20)), "conflict");
    assert_eq!(
        w.m.balance(&format!("creator:{}", w.maker), USD).unwrap(),
        900_000
    );
    assert_eq!(
        w.m.balance(&format!("bought:{}", w.user), USD).unwrap(),
        4_000_000
    );

    // Never delivered: back. Delivered and silence: paid.
    let (late, quiet) = (quoted(&mut w, 100_000), quoted(&mut w, 100_000));
    for j in [late, quiet] {
        w.m.approve(w.user, j, HASH, 100_000, None, NOW).unwrap();
    }
    w.m.deliver(w.maker, quiet, HASH2, NOW).unwrap();
    assert_eq!(code(w.m.deliver(w.maker, late, HASH2, NOW + 3601)), "ended");
    assert_eq!(w.m.end_jobs(NOW + 3601).unwrap(), 1);
    assert_eq!(w.m.end_jobs(NOW + 4 * DAY).unwrap(), 1);
    assert_eq!(w.m.end_jobs(NOW + 4 * DAY).unwrap(), 0);
    assert_eq!(w.m.job(w.user, late).unwrap().state, "refunded");
    assert_eq!(
        w.m.balance(&format!("bought:{}", w.user), USD).unwrap(),
        3_900_000
    );

    // A complaint is decided by somebody else, here half and half.
    let id = quoted(&mut w, 1_000_000);
    w.m.approve(w.user, id, HASH, 1_000_000, None, NOW).unwrap();
    w.m.deliver(w.maker, id, HASH2, NOW).unwrap();
    w.m.complain(w.user, id, NOW).unwrap();
    assert_eq!(code(w.m.accept(w.user, id, NOW)), "conflict");
    assert_eq!(code(w.m.resolve(w.user, id, 0, NOW)), "denied");
    w.m.resolve(w.boss, id, 500_000, NOW).unwrap();
    assert_eq!(
        w.m.balance(&format!("bought:{}", w.user), USD).unwrap(),
        3_400_000
    );
    assert_eq!(w.m.balance(&format!("held:hire:{id}"), USD).unwrap(), 0);
    w.done();
}

#[test]
fn a_worker_stays_inside_its_budget() {
    let mut w = world("budget");
    w.credit(w.user, 2, 5_000_000);
    let b =
        w.m.budget(
            w.user,
            "developer",
            500_000,
            800_000,
            Some(w.maker),
            NOW + DAY,
        )
        .unwrap();
    let ids = [600_000, 500_000, 400_000, 300_000].map(|p| (quoted(&mut w, p), p));
    let mut go = |i: usize| w.m.approve(w.user, ids[i].0, HASH, ids[i].1, Some(b), NOW);
    assert_eq!(code(go(0)), "limit", "too much for one job");
    go(1).unwrap();
    assert_eq!(code(go(2)), "limit", "too much in all");
    go(3).unwrap();
    // Money that comes back can be spent again, until the owner says stop.
    w.m.end_jobs(NOW + 3601).unwrap();
    let id = quoted(&mut w, 400_000);
    w.m.approve(w.user, id, HASH, 400_000, Some(b), NOW)
        .unwrap();
    w.m.close_budget(w.user, b).unwrap();
    let id = quoted(&mut w, 1000);
    assert_eq!(
        code(w.m.approve(w.user, id, HASH, 1000, Some(b), NOW)),
        "limit"
    );
    w.done();
}

#[test]
fn the_journal_never_changes() {
    let mut w = world("journal");
    w.m.add_to_fund("a", 100, false, NOW).unwrap();
    w.m.add_to_fund("a", 100, false, NOW).unwrap();
    assert_eq!(w.m.balance("fund", USD).unwrap(), 100);
    assert_eq!(code(w.m.add_to_fund("a", 101, false, NOW)), "conflict");
    assert_eq!(code(w.m.add_to_fund("b", 1, true, NOW)), "limit");
    for sql in [
        "UPDATE postings SET amount = 1",
        "DELETE FROM postings",
        "UPDATE journal SET at = 0",
        "DELETE FROM journal",
    ] {
        assert!(w.m.0.execute(sql, []).is_err(), "{sql}");
    }
    assert!(ledger::post(&w.m.0, "x", "x", NOW, &[ledger::usd("fund", "langrad", -5)]).is_err());
    w.m.audit().unwrap();
    // Somebody edits the file by hand.
    w.m.0
        .execute(
            "UPDATE balances SET amount = amount + 1 WHERE account = 'fund'",
            [],
        )
        .unwrap();
    assert!(w.m.audit().is_err());
    let _ = std::fs::remove_dir_all(&w.home);
}

#[test]
fn rules_that_make_no_sense_are_refused() {
    let mut w = world("rules");
    let bad: [fn(&mut Policy); 6] = [
        |p| p.sponsored.fund = 1,
        |p| p.paid = shares(0, 0, 0, 0),
        |p| p.sale.compute = 1,
        |p| p.unit = 0,
        |p| p.levels.reverse(),
        |p| p.token = "0x12".into(),
    ];
    for change in bad {
        let mut p = rules();
        change(&mut p);
        assert!(w.m.set_policy(&p, NOW).is_err());
    }
    // Without rules nothing can be done.
    let home = w.home.join("none");
    assert_eq!(
        code(Market::open(&home).unwrap().challenge(&wallet(1), NOW)),
        "off"
    );
    w.done();
}

#[test]
fn public_totals_hide_small_groups() {
    let mut w = world("public");
    w.m.add_to_fund("start", 10_000_000, false, NOW).unwrap();
    for n in 10..15 {
        let who = join(&mut w.m, n);
        let id = format!("request-{n}");
        w.m.claim(who, &held(100), NOW).unwrap();
        w.m.reserve(&id, who, w.v, w.computer, 900, 0, NOW).unwrap();
        w.m.settle(&id, 900, NOW).unwrap();
        let seen = w.m.public_day(NOW / DAY, NOW + DAY).unwrap();
        assert_eq!(
            seen.charged.is_some(),
            n == 14,
            "shown from the fifth person on"
        );
    }
    assert_eq!(code(w.m.public_day(NOW / DAY, NOW)), "wait");
    let day = w.m.public_day(NOW / DAY, NOW + DAY).unwrap();
    let all = [day.people, day.charged, day.creators, day.computers].map(Option::unwrap);
    assert_eq!(all, [5, 45_000, 25_000, 20_000]);
    let f = w.m.public_fund().unwrap();
    assert_eq!(
        (f.free, f.promised, f.reserved, f.used),
        (9_500_000, 455_000, 0, 45_000)
    );
    w.done();
}

/// Thousands of steps in a random order. Whatever happens, everything adds up.
#[test]
fn any_order_adds_up() {
    let mut w = world("random");
    w.m.add_to_fund("start", 3_000_000, false, NOW).unwrap();
    w.credit(w.user, 2, 20_000_000);
    let mut x = 42_u64;
    let mut dice = |n: u64| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % n) as i64
    };
    let (mut now, mut open, mut worked) = (NOW, Vec::<(String, i64)>::new(), 0);
    let mut used = Vec::<String>::new();
    for i in 0..3000 {
        let ok = match dice(9) {
            0 => {
                now += dice(9000);
                w.m.close_days(now).is_ok()
            }
            1 => {
                w.m.claim(
                    w.user,
                    &Held {
                        seen: now,
                        ..held(dice(2000))
                    },
                    now,
                )
                .is_ok()
            }
            2 | 3 => {
                let (id, units) = (format!("random-{i}"), 1 + dice(20_000));
                let ok =
                    w.m.reserve(&id, w.user, w.v, w.computer, units, dice(200_000), now)
                        .is_ok();
                if ok {
                    open.push((id, units));
                }
                ok
            }
            4 | 5 if !open.is_empty() => {
                let (id, units) = open.swap_remove(dice(open.len() as u64) as usize);
                used.push(id.clone());
                w.m.settle(&id, dice(units as u64 + 1), now).is_ok()
            }
            6 if !used.is_empty() => {
                let id = &used[dice(used.len() as u64) as usize];
                let source = format!("{id}:{}", if dice(2) == 0 { "paid" } else { "included" });
                w.m.dispute(w.user, &source, now).is_ok()
                    && w.m.decide(w.boss, &source, dice(2) == 0, now).is_ok()
            }
            7 => match w.m.propose_payout(
                w.boss,
                &Price {
                    seen: now,
                    ..price()
                },
                now,
            ) {
                Ok(Some(b)) if dice(2) == 0 => w.m.cancel_payout(w.boss, b, now).is_ok(),
                Ok(Some(b)) => {
                    w.m.approve_payout(w.boss2, b).unwrap();
                    let sum = w.m.payout_lines(b).unwrap().iter().map(|l| l.tokens).sum();
                    w.m.payout_calls(b).unwrap();
                    w.m.payout_done(b, &format!("0x{i}"), sum, now).is_ok()
                }
                _ => false,
            },
            _ => false,
        };
        worked += i32::from(ok);
        if i % 100 == 0 {
            w.m.audit().unwrap();
        }
    }
    assert!(worked > 800, "only {worked} steps did something");
    let e = w.m.earned(w.maker, now).unwrap();
    assert!(e.paid > 0 && e.reversed > 0, "{e:?}");
    let owed = w.m.balance(&format!("creator:{}", w.maker), USD).unwrap();
    assert_eq!(
        owed,
        e.waiting + e.ready,
        "what is owed is what the creator sees"
    );
    w.done();
}

#[test]
fn a_base_model_must_be_there_for_everybody() {
    let mut w = world("bases");
    let mut try_it = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut p = package("other");
        change(&mut p.base);
        w.m.submit(w.maker, &p, NOW)
    };
    for at in [
        "made on this computer from x, https://huggingface.co/a",
        "http://huggingface.co/a",
        "https://huggingface.co.evil.example/a",
        "https://evil.example/https://huggingface.co/",
        "built-in",
    ] {
        assert_eq!(
            code(try_it(&|b| b["source"] = at.into())),
            "invalid",
            "{at}"
        );
    }
    for name in ["../x", ".x", ""] {
        assert_eq!(
            code(try_it(&|b| b["files"][0]["path"] = name.into())),
            "invalid"
        );
        assert_eq!(code(try_it(&|b| b["name"] = name.into())), "invalid");
    }
    let away = "https://evil.example/file";
    assert_eq!(
        code(try_it(&|b| b["files"][0]["from"] = away.into())),
        "invalid"
    );
    assert_eq!(code(try_it(&|b| b["license"] = " ".into())), "invalid");
    assert_eq!(
        code(try_it(&|b| b["files"] = serde_json::json!([]))),
        "invalid"
    );
    try_it(&|b| {
        b["source"] = "built-in".into();
        b["name"] = "langrad-tiny".into();
    })
    .unwrap();
    // What waits for a review is not shown to others.
    let waits = try_it(&|_| ()).unwrap();
    assert_eq!(code(w.m.base_of(None, waits)), "sign-in");
    assert_eq!(code(w.m.base_of(Some(w.user), waits)), "denied");
    assert_eq!(w.m.base_of(Some(w.maker), waits).unwrap(), base());
    w.done();
}

#[test]
fn a_computer_is_connected_once_and_by_the_right_person() {
    let mut w = world("apps");
    let l = w.m.start_link("Mira's\nMac", NOW).unwrap();
    assert_eq!(w.m.link(&l.code, NOW).unwrap(), "Mira'sMac");
    assert_eq!(w.m.finish_link(&l.secret, NOW).unwrap(), None, "not yet");
    assert_eq!(code(w.m.finish_link("link-other", NOW)), "ended");
    assert_eq!(code(w.m.allow_link(w.user, "AAAA-AAAA", NOW)), "missing");
    assert_eq!(code(w.m.allow_link(w.user, &l.code, NOW + 600)), "missing");
    w.m.allow_link(w.user, &l.code, NOW).unwrap();
    assert_eq!(
        code(w.m.allow_link(w.maker, &l.code, NOW)),
        "missing",
        "taken"
    );
    let own = w.m.finish_link(&l.secret, NOW).unwrap().unwrap();
    assert_eq!(code(w.m.finish_link(&l.secret, NOW)), "ended", "only once");
    assert_eq!(w.m.app_account(&own, NOW).unwrap(), w.user);
    assert_eq!(code(w.m.app_account(&l.secret, NOW)), "sign-in");
    assert_eq!(code(w.m.app_account(&own, NOW + 365 * DAY)), "sign-in");
    // The books do not hold the secret itself.
    let kept: String =
        w.m.0
            .query_row("SELECT secret FROM apps", [], |r| r.get(0))
            .unwrap();
    assert!(!own.contains(&kept) && kept != own);
    let id = w.m.apps(w.user).unwrap()[0].id;
    assert_eq!(code(w.m.remove_app(w.maker, id)), "missing");
    w.m.remove_app(w.user, id).unwrap();
    assert_eq!(code(w.m.app_account(&own, NOW)), "sign-in");
    w.done();
}

/// A chain service that says who made an entry and which entries a block has
struct Entries {
    creator: String,
    logs: serde_json::Value,
}
impl chain::node::Node for Entries {
    fn ask(&self, q: &chain::node::Ask) -> anyhow::Result<serde_json::Value> {
        use chain::node::Ask;
        Ok(match q {
            Ask::ChainNumber => format!("0x{:x}", rules().chain).into(),
            Ask::Read(..) => {
                format!("{}{}", chain::value::padded(&self.creator), "0".repeat(192)).into()
            }
            Ask::Logs { .. } => self.logs.clone(),
            _ => anyhow::bail!("not asked here"),
        })
    }
}

#[test]
fn only_a_true_entry_on_the_chain_is_remembered() {
    let mut w = world("chain");
    let tx = format!("0x{}", "cd".repeat(32));
    let node = |creator: u8, data: &str, tx: &str| Entries {
        creator: wallet(creator),
        logs: serde_json::json!([{
            "address": C, "transactionHash": tx, "data": format!("0x{data}"),
            "topics": ["0x00", format!("0x{:064x}", 7), format!("0x{:064x}", 2)],
        }]),
    };
    let (maker, user, v) = (w.maker, w.user, w.v);
    let mut enter = |n: &Entries, who: i64, tx: &str| w.m.record(n, C, who, v, 7, 90, tx);
    // Made by another wallet, for another file, in another transaction, or asked by somebody else
    assert_eq!(code(enter(&node(2, HASH, &tx), maker, &tx)), "denied");
    assert_eq!(code(enter(&node(1, HASH2, &tx), maker, &tx)), "denied");
    let other = format!("0x{}", "ee".repeat(32));
    assert_eq!(code(enter(&node(1, HASH, &other), maker, &tx)), "denied");
    assert_eq!(code(enter(&node(1, HASH, &tx), user, &tx)), "missing");
    assert_eq!(code(enter(&node(1, HASH, &tx), maker, "0x12")), "invalid");
    let r = enter(
        &node(1, HASH, &tx),
        maker,
        &tx.to_uppercase().replace("0X", "0x"),
    )
    .unwrap();
    assert_eq!(
        (r.agent, r.n, r.block, r.tx.as_str()),
        (7, 2, 90, tx.as_str())
    );
    assert_eq!(code(enter(&node(1, HASH, &tx), maker, &tx)), "conflict");
    assert_eq!(w.m.search("rust").unwrap()[0].onchain.as_ref(), Some(&r));
    assert_eq!(w.m.my_work(maker).unwrap()[0].onchain.as_ref(), Some(&r));
    w.done();
}
