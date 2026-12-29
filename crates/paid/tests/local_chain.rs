//! A visitor pays with a real token contract, on a chain that runs only on
//! this computer. Needs Foundry; run it with `tools/test-money.sh`.
//! The keys are the public test keys that Anvil prints. They are worth nothing.

use anyhow::{Result, ensure};
use chain::node::{Ask, Node};
use paid::{Books, PaidDoor, Received, Terms};
use serde_json::{Value, json};
use share::host::{Door, Open};
use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

const OWNER: &str = "ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80";
const VISITOR: &str = "59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690d";
const CREATOR: &str = "0x3c44cdddb6a900fa2b585dd299e03d12fa4293bc";

struct Local {
    url: String,
    run: Child,
    tools: PathBuf,
}

impl Drop for Local {
    fn drop(&mut self) {
        let _ = self.run.kill();
        let _ = self.run.wait();
    }
}

impl Local {
    fn start() -> Self {
        let tools = std::env::var_os("FOUNDRY").map_or_else(
            || std::env::home_dir().unwrap().join(".foundry/bin"),
            PathBuf::from,
        );
        // Another program can take the free port before Anvil does.
        (0..5)
            .find_map(|_| Self::try_start(&tools))
            .expect("the local chain did not start")
    }

    fn try_start(tools: &Path) -> Option<Self> {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port().to_string();
        drop(free);
        let run = Command::new(tools.join("anvil"))
            .args(["--host", "127.0.0.1", "--port", &port, "--silent"])
            .stdout(Stdio::null())
            .spawn()
            .expect("Foundry is needed");
        let mut me = Self {
            url: format!("http://127.0.0.1:{port}"),
            run,
            tools: tools.into(),
        };
        for _ in 0..100 {
            // It ends at once when the port is taken; someone else may answer there.
            let answers = me.ask(&Ask::Block("latest")).is_ok();
            if me.run.try_wait().unwrap().is_some() {
                return None;
            }
            if answers {
                return Some(me);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        None
    }

    fn cast(&self, args: &[&str]) -> Result<String> {
        let mut all = vec![args[0], "--rpc-url", &self.url];
        all.extend(&args[1..]);
        let out = Command::new(self.tools.join("cast")).args(all).output()?;
        let wrong = String::from_utf8_lossy(&out.stderr);
        ensure!(out.status.success(), "{wrong}");
        Ok(String::from_utf8(out.stdout)?.trim().to_string())
    }

    fn token(&self) -> String {
        let supply = format!("1{}", "0".repeat(27));
        let owner = "0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266";
        let out = Command::new(self.tools.join("forge"))
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../contracts"))
            .args(["create", "--broadcast", "--json", "--rpc-url", &self.url])
            .args(["--private-key", OWNER, "src/Token.sol:Token"])
            .args(["--constructor-args", "Test token", "TEST", &supply, owner])
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        v["deployedTo"].as_str().unwrap().to_lowercase()
    }

    fn pay(&self, key: &str, token: &str, to: &str, units: u128) {
        let f = "transfer(address,uint256)";
        self.cast(&[
            "send",
            "--private-key",
            key,
            token,
            f,
            to,
            &units.to_string(),
        ])
        .unwrap();
    }
}

impl Node for Local {
    fn ask(&self, q: &Ask) -> Result<Value> {
        let (method, params) = q.question();
        let text = self.cast(&["rpc", method, "--raw", &params.to_string()])?;
        Ok(serde_json::from_str(&text)?)
    }
}

#[test]
#[ignore = "needs Foundry; run tools/test-money.sh"]
fn a_visitor_pays_and_gets_the_answers() {
    let c = Local::start();
    let token = c.token();
    let one = 10u128.pow(18);
    c.pay(
        OWNER,
        &token,
        "0x70997970c51812dc3a010c7d01b50e0d17dc79c8",
        100 * one,
    );
    let t = Terms::new(&c, "worker", &token, CREATOR, "2.5", 3).unwrap();
    assert_eq!(t.line(), "2.5 TEST for 3 answers");
    let file = std::env::temp_dir().join(format!("langrad-paid-chain-{}", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let mut door = PaidDoor {
        books: Books::open(&file).unwrap(),
        terms: t.clone(),
        open: Open::new(10),
    };
    door.books.agree(&t, 1).unwrap();
    door.books.follow(&c, &t, 2).unwrap();
    let ask = share::Ask {
        id: "abcdefgh".into(),
        question: Some("Hi".into()),
        turns: vec![],
    };
    let told = door.enter("ann", &ask).unwrap_err();
    let (_, rest) = told.split_once("exactly ").unwrap();
    let amount = rest.split(' ').next().unwrap();
    let units: u128 = chain::value::smallest(amount, 18).unwrap().parse().unwrap();
    c.pay(VISITOR, &token, CREATOR, units);
    // Two blocks have to follow first.
    assert!(door.books.follow(&c, &t, 2).unwrap().is_empty());
    c.cast(&["rpc", "anvil_mine", "0x2"]).unwrap();
    let news = door.books.follow(&c, &t, 2).unwrap();
    assert!(matches!(&news[..], [Received { amount: a, .. }] if a == amount));
    for _ in 0..3 {
        door.enter("ann", &ask).unwrap();
    }
    assert!(door.enter("ann", &ask).is_err(), "three answers were paid");
    // The money is with the creator, and nowhere in between.
    let data = json!([{"to": token, "data": format!("0x70a08231{}", &chain::value::padded(CREATOR)[2..])}, "latest"]);
    let held = c
        .cast(&["rpc", "eth_call", "--raw", &data.to_string()])
        .unwrap();
    let held = chain::value::number(held.trim_matches('"')).unwrap();
    assert_eq!(held, units);
}
