//! The whole way of the money with the real contracts on a chain that runs
//! only on this computer. Needs Foundry; run it with `tools/test-money.sh`.
//! The keys are the public test keys that Anvil prints. They are worth nothing.

use anyhow::{Context, Result, ensure};
use chain::node::{Ask, Node};
use market::{
    Level, Market, Policy, Refused, Shares,
    catalog::Package,
    ledger::{TOKEN, USD},
    pay::Price,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

const KEYS: [&str; 7] = [
    "ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80",
    "59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690d",
    "5de4111afa1a4b94908f83103eb1f1706367c2e68ca870fc3fb9a804cdab365a",
    "7c852118294e51e653712a81e05800f419141751be58f605c371e15141b007a6",
    "47e179ec197488593b187f80a00eb0da91f1b9d0b13f8733639f19c30a34926a",
    "8b3a350cf5c34c9194ca85829a2df0ec3153be0318b5e2d3348e872092edffba",
    "92db14e403b83dfe3df233f83dfa3a0d7096f21ca9b0d6d6b8d88b2b4ec1564e",
];
const OWNER: usize = 0;
const MAKER: usize = 1;
const USER: usize = 2;
const COMPUTER: usize = 3;
const PROPOSER: usize = 4;
const APPROVER: usize = 5;
const TREASURY: usize = 6;
const DAY: i64 = 86_400;
const ONE: i64 = 1_000_000_000;
/// 23:00 UTC, so that the test can walk over midnight
const START: i64 = 1_798_502_400 - 3600;

struct Local {
    url: String,
    run: Child,
    tools: PathBuf,
    contracts: PathBuf,
}

impl Drop for Local {
    fn drop(&mut self) {
        let _ = self.run.kill();
        let _ = self.run.wait();
    }
}

impl Local {
    fn start() -> Self {
        let tools = std::env::var("FOUNDRY").map_or_else(
            |_| Path::new(&std::env::var("HOME").unwrap()).join(".foundry/bin"),
            PathBuf::from,
        );
        // Another program can take the free port before Anvil does.
        (0..5)
            .find_map(|_| Self::try_start(&tools))
            .expect("the local chain did not start")
    }

    fn try_start(tools: &Path) -> Option<Self> {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let run = Command::new(tools.join("anvil"))
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--silent",
            ])
            .args([
                "--timestamp",
                &START.to_string(),
                "--slots-in-an-epoch",
                "1",
            ])
            .stdout(Stdio::null())
            .spawn()
            .expect("Foundry is needed");
        let mut me = Self {
            url: format!("http://127.0.0.1:{port}"),
            run,
            tools: tools.into(),
            contracts: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts"),
        };
        for _ in 0..100 {
            // It ends at once when the port is taken; someone else may answer there.
            let answers = me.rpc("eth_chainId", &json!([])).is_ok();
            if me.run.try_wait().unwrap().is_some() {
                return None;
            }
            if answers {
                return Some(me);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        None
    }

    fn cast(&self, args: &[&str]) -> Result<String> {
        let out = Command::new(self.tools.join("cast")).args(args).output()?;
        ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stdout)?.trim().to_string())
    }

    fn rpc(&self, method: &str, params: &Value) -> Result<Value> {
        let text = self.cast(&[
            "rpc",
            "--rpc-url",
            &self.url,
            method,
            "--raw",
            &params.to_string(),
        ])?;
        serde_json::from_str(&text).context(text)
    }

    fn wallet(&self, who: usize) -> String {
        self.cast(&["wallet", "address", "--private-key", KEYS[who]])
            .unwrap()
            .to_lowercase()
    }

    fn sign(&self, who: usize, text: &str) -> String {
        self.cast(&["wallet", "sign", "--private-key", KEYS[who], text])
            .unwrap()
    }

    fn deploy(&self, name: &str, args: &[&str]) -> String {
        let out = Command::new(self.tools.join("forge"))
            .current_dir(&self.contracts)
            .args([
                "create",
                "--broadcast",
                "--json",
                "--rpc-url",
                &self.url,
                "--private-key",
                KEYS[OWNER],
            ])
            .arg(format!("src/{name}.sol:{name}"))
            .args(["--constructor-args"])
            .args(args)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let v: Value = serde_json::from_str(text.trim())
            .unwrap_or_else(|_| panic!("{name}: {text} {}", String::from_utf8_lossy(&out.stderr)));
        v["deployedTo"].as_str().unwrap().to_lowercase()
    }

    /// Send a transaction as this person; an error when the contract refuses
    fn send(&self, who: usize, to: &str, rest: &[&str]) -> Result<()> {
        let mut args = vec![
            "send",
            "--rpc-url",
            &self.url,
            "--private-key",
            KEYS[who],
            "--json",
            to,
        ];
        args.extend(rest);
        let v: Value = serde_json::from_str(&self.cast(&args)?)?;
        ensure!(v["status"] == "0x1", "refused");
        Ok(())
    }

    fn balance(&self, token: &str, who: &str) -> i64 {
        let raw = self
            .cast(&[
                "call",
                "--rpc-url",
                &self.url,
                token,
                "balanceOf(address)(uint256)",
                who,
            ])
            .unwrap();
        (raw.split(' ').next().unwrap().parse::<u128>().unwrap() / 1_000_000_000) as i64
    }

    fn time(&self) -> i64 {
        let b = self
            .rpc("eth_getBlockByNumber", &json!(["latest", false]))
            .unwrap();
        i64::from_str_radix(&b["timestamp"].as_str().unwrap()[2..], 16).unwrap()
    }

    /// Later blocks make the earlier ones final.
    fn wait(&self, seconds: i64) {
        self.rpc(
            "anvil_mine",
            &json!(["0x8", format!("0x{:x}", seconds / 8)]),
        )
        .unwrap();
    }
}

impl Node for Local {
    fn ask(&self, q: &Ask) -> Result<Value> {
        let (method, params) = q.question();
        self.rpc(method, &params)
    }
}

fn code<T>(r: Result<T>) -> &'static str {
    r.err().unwrap().downcast::<Refused>().unwrap().code
}

#[test]
#[ignore = "needs Foundry; run tools/test-money.sh"]
fn from_the_token_to_the_payout() {
    let c = Local::start();
    let w: Vec<String> = (0..7).map(|i| c.wallet(i)).collect();
    let supply = format!("{}{}", 1_000_000, "0".repeat(18));
    let token = c.deploy("Token", &["Test token", "TEST", &supply, &w[OWNER]]);
    let checkout = c.deploy("Checkout", &[&token, &w[TREASURY]]);
    let cap = format!("1000{}", "0".repeat(18));
    let payouts = c.deploy(
        "Payouts",
        &[
            &token,
            &w[TREASURY],
            &w[OWNER],
            &w[OWNER],
            &w[PROPOSER],
            &w[APPROVER],
            &cap,
            &cap,
        ],
    );
    let amount = |tokens: i64| format!("{tokens}{}", "0".repeat(9));
    let give = |who: usize, tokens: i64| {
        c.send(
            OWNER,
            &token,
            &["transfer(address,uint256)", &w[who], &amount(tokens)],
        )
        .unwrap();
    };
    give(USER, 1000 * ONE);

    let home = std::env::temp_dir().join(format!("langrad-local-chain-{}", std::process::id()));
    let mut m = Market::open(&home).unwrap();
    let shares = |creator, compute, langrad, fund| Shares {
        creator,
        compute,
        langrad,
        fund,
    };
    m.set_policy(
        &Policy {
            site: "test.invalid".into(),
            chain: 31337,
            token: token.clone(),
            checkout: checkout.clone(),
            payouts: payouts.clone(),
            unit: 10,
            levels: vec![Level {
                name: "Holder".into(),
                from: 100 * ONE,
                daily_units: 10_000,
            }],
            paid: shares(50, 30, 15, 5),
            sponsored: shares(5, 4, 0, 0),
            sale: shares(90, 0, 10, 0),
            hold: DAY,
            least_payout: 1000,
            review: DAY,
            quote: 3600,
            fresh: 3600,
        },
        START,
    )
    .unwrap();
    m.check_contracts(&c).unwrap();

    // Sign in. No transaction is sent and no balance changes.
    let before: Vec<i64> = w.iter().map(|a| c.balance(&token, a)).collect();
    let mut join = |who: usize| {
        let text = m.challenge(&w[who], c.time()).unwrap();
        m.sign_in(&text, &c.sign(who, &text), c.time()).unwrap()
    };
    let [maker, user, computer, proposer, approver] =
        [MAKER, USER, COMPUTER, PROPOSER, APPROVER].map(&mut join);
    assert_eq!(
        before,
        w.iter().map(|a| c.balance(&token, a)).collect::<Vec<_>>()
    );

    // What was not held at midnight counts from the next day.
    m.add_to_fund("start", 1_000_000, false, START).unwrap();
    c.wait(2 * 3600); // now 01:00
    give(MAKER, 500 * ONE); // bought after midnight
    c.wait(80);
    let now = c.time();
    let held = m.held(&c, user, now).unwrap();
    assert_eq!((held.at_midnight, held.now), (1000 * ONE, 1000 * ONE));
    assert_eq!(m.claim(user, &held, now).unwrap().units, 10_000);
    let late = m.held(&c, maker, now).unwrap();
    assert_eq!((late.at_midnight, late.now), (0, 500 * ONE));
    assert_eq!(m.claim(maker, &late, now).unwrap().level, "Free");

    // Buy credits with the token.
    let price = |now| Price {
        usd: 250_000,
        tokens: ONE,
        seen: now,
        from: "test".into(),
    };
    let q = m.quote(user, 1_000_000, &price(now), now).unwrap();
    let (sum, until) = (amount(q.tokens), q.until.to_string());
    let pay = ["pay(bytes32,uint256,uint256)", &q.id, &sum, &until];
    assert!(
        c.send(USER, &checkout, &pay).is_err(),
        "not without permission for the token"
    );
    c.send(USER, &token, &["approve(address,uint256)", &checkout, &sum])
        .unwrap();
    c.send(USER, &checkout, &pay).unwrap();
    assert!(
        c.send(USER, &checkout, &pay).is_err(),
        "an order is paid once"
    );
    assert_eq!(m.follow(&c, 0, now).unwrap().credited, 0, "not final yet");
    c.wait(80);
    let news = m.follow(&c, 0, now).unwrap();
    assert_eq!((news.credited, news.problems.len()), (1, 0));
    assert_eq!(m.follow(&c, 0, now).unwrap().credited, 0);
    assert_eq!(m.pass(user, now).unwrap().bought, 1_000_000);

    // The operator is not used up by a stranger who sends the wrong amount.
    let q2 = m.quote(user, 1_000_000, &price(now), now).unwrap();
    c.send(
        MAKER,
        &token,
        &["approve(address,uint256)", &checkout, &amount(ONE)],
    )
    .unwrap();
    c.send(
        MAKER,
        &checkout,
        &["pay(bytes32,uint256,uint256)", &q2.id, &amount(ONE), &until],
    )
    .unwrap();
    c.wait(80);
    let news = m.follow(&c, 0, now).unwrap();
    assert!(
        news.credited == 0 && news.problems[0].contains("another wallet"),
        "{news:?}"
    );

    // A creator's worker is used, first with included units and then with credits.
    m.give_role(proposer, "payer").unwrap();
    m.give_role(proposer, "reviewer").unwrap();
    m.give_role(approver, "payer").unwrap();
    m.become_creator(maker, "maker").unwrap();
    let digest = "a".repeat(64);
    let tests = market::package::Tests {
        suite: "general-1".into(),
        total: 25,
        before: 18,
        after: 18,
    };
    let package = Package {
        name: "rust-expert".into(),
        digest: digest.clone(),
        about: "test".into(),
        terms: "test".into(),
        base: serde_json::json!({
            "name": "langrad-tiny", "license": "MIT", "source": "built-in", "revision": "1",
            "files": [{"path": "config.json", "size": 1, "sha256": digest}],
        }),
        tests: Some(tests.clone()),
        read: 1,
        write: 1,
        sponsored: true,
    };
    let v = m.submit(maker, &package, now).unwrap();
    m.checked(proposer, v, &digest, &tests).unwrap();
    m.review(proposer, v, &digest, true, "").unwrap();
    m.reserve("request-1", user, v, computer, 90_000, 800_000, now)
        .unwrap();
    let r = m.settle("request-1", 90_000, now).unwrap();
    assert_eq!((r.included, r.charged), (10_000, 800_000));

    // Pay out. The contract must hold the tokens, and only the exact list works.
    c.wait(DAY + 80);
    let now = c.time();
    let batch = m
        .propose_payout(proposer, &price(now), now)
        .unwrap()
        .unwrap();
    m.approve_payout(approver, batch).unwrap();
    let sum: i64 = m
        .payout_lines(batch)
        .unwrap()
        .iter()
        .map(|l| l.tokens)
        .sum();
    let calls = m.payout_calls(batch).unwrap();
    let go = |who, i: usize| c.send(who, &calls[i].to, &[&calls[i].data]);
    assert!(go(PROPOSER, 2).is_err(), "nobody agreed yet");
    go(PROPOSER, 0).unwrap();
    assert!(go(PROPOSER, 1).is_err(), "the same person cannot agree");
    go(APPROVER, 1).unwrap();
    assert!(go(OWNER, 2).is_err(), "there is no money in the contract");
    c.send(
        TREASURY,
        &token,
        &["transfer(address,uint256)", &payouts, &amount(sum)],
    )
    .unwrap();
    let changed = calls[2].data.replacen(&w[COMPUTER][2..], &w[USER][2..], 1);
    assert_ne!(changed, calls[2].data);
    assert!(
        c.send(OWNER, &payouts, &[&changed]).is_err(),
        "another list"
    );
    go(OWNER, 2).unwrap();
    assert!(go(OWNER, 2).is_err(), "paid once");
    assert_eq!(m.earned(maker, now).unwrap().paid, 0, "not final yet");
    c.wait(80);
    assert_eq!(m.follow(&c, 0, now).unwrap().paid_out, [batch]);
    assert!(m.follow(&c, 0, now).unwrap().paid_out.is_empty());

    // 100000 of included work gives 5/9 to the creator, 800000 of paid work a half.
    let e = m.earned(maker, now).unwrap();
    assert_eq!((e.paid, e.sponsored), (455_555, 55_555));
    let line = m
        .payout_lines(batch)
        .unwrap()
        .into_iter()
        .find(|l| l.wallet == w[MAKER])
        .unwrap();
    assert_eq!(line.tokens, 1_822_220_000);
    assert_eq!(c.balance(&token, &w[MAKER]), 500 * ONE - ONE + line.tokens);

    // A payout that is cancelled on the chain comes back and is paid later.
    m.reserve("request-2", user, v, computer, 10_000, 100_000, now)
        .unwrap();
    m.settle("request-2", 10_000, now).unwrap();
    c.wait(DAY + 80);
    let now = c.time();
    let second = m
        .propose_payout(proposer, &price(now), now)
        .unwrap()
        .unwrap();
    m.approve_payout(approver, second).unwrap();
    let calls = m.payout_calls(second).unwrap();
    c.send(PROPOSER, &payouts, &[&calls[0].data]).unwrap();
    assert_eq!(code(m.cancel_payout(proposer, second, now)), "conflict");
    c.send(
        APPROVER,
        &payouts,
        &["cancel(bytes32)", &format!("0x{}", &calls[0].data[10..74])],
    )
    .unwrap();
    c.wait(80);
    assert_eq!(m.follow(&c, 0, now).unwrap().cancelled, [second]);
    assert_eq!(m.earned(maker, now).unwrap().ready, 50_000);

    // The books and the chain agree to the last billionth, and add up.
    let (ours, there) = m.compare_treasury(&c, &w[TREASURY]).unwrap();
    assert_eq!(ours, there);
    assert_eq!(m.balance("treasury", TOKEN).unwrap() + ONE, ours);
    assert_eq!(m.balance(&format!("bought:{user}"), USD).unwrap(), 100_000);
    m.audit().unwrap();
    let _ = std::fs::remove_dir_all(&home);
}
