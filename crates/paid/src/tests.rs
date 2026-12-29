use super::*;
use share::host::Open;
use std::cell::RefCell;

const TOKEN: &str = "0x3333333333333333333333333333333333333333";
const OTHER: &str = "0x5555555555555555555555555555555555555555";
const WALLET: &str = "0x4444444444444444444444444444444444444444";
const PAYER: &str = "0x1111111111111111111111111111111111111111";

struct Pretend {
    newest: RefCell<u64>,
    logs: RefCell<Vec<Value>>,
    places: u32,
}

impl Pretend {
    fn new() -> Self {
        Self {
            newest: RefCell::new(1000),
            logs: RefCell::default(),
            places: 18,
        }
    }

    fn pay(&self, token: &str, to: &str, units: u128) {
        let n = {
            let mut b = self.newest.borrow_mut();
            *b += 1;
            *b
        };
        self.logs.borrow_mut().push(json!({
            "address": token, "data": format!("0x{units:064x}"),
            "topics": [topic("Transfer(address,address,uint256)"), padded(PAYER), padded(to)],
            "blockNumber": format!("0x{n:x}"), "logIndex": "0x0",
            "transactionHash": format!("0x{n:064x}"),
        }));
    }
}

impl Node for Pretend {
    fn ask(&self, q: &Look) -> Result<Value> {
        Ok(match q {
            Look::Block(_) => json!({"number": format!("0x{:x}", *self.newest.borrow())}),
            Look::Code(a) => json!(if *a == TOKEN { "0x60" } else { "0x" }),
            Look::Read(_, d) if **d == topic("decimals()")[..10] => {
                json!(format!("0x{:064x}", self.places))
            }
            Look::Read(..) => json!(format!("0x{:0<64}", "434f494e")), // COIN
            // Sends everything in these blocks, also what was not asked for
            Look::Logs { from, to, .. } => {
                let fits = |l: &&Value| {
                    let b = number(l["blockNumber"].as_str().unwrap()).unwrap() as u64;
                    (*from..=*to).contains(&b)
                };
                json!(self.logs.borrow().iter().filter(fits).collect::<Vec<_>>())
            }
            _ => anyhow::bail!("not asked in these tests"),
        })
    }
}

fn terms(n: &Pretend) -> Terms {
    Terms::new(n, "worker", TOKEN, WALLET, "5", 2).unwrap()
}

fn file(name: &str) -> std::path::PathBuf {
    let f = std::env::temp_dir().join(format!("langrad-paid-{name}-{}", std::process::id()));
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{end}", f.display()));
    }
    f
}

fn ask() -> Ask {
    Ask {
        id: "abcdefgh".into(),
        question: Some("Hi".into()),
        turns: vec![],
    }
}

fn door(name: &str, t: Terms) -> PaidDoor {
    let books = Books::open(&file(name)).unwrap();
    books.agree(&t, 1).unwrap();
    PaidDoor {
        books,
        terms: t,
        open: Open::new(100),
    }
}

#[test]
fn pay_once_get_the_pack_once() {
    let n = Pretend::new();
    let t = terms(&n);
    assert_eq!(t.line(), "5 COIN for 2 answers");
    let mut d = door("once", t.clone());
    assert!(d.books.follow(&n, &t, 0).unwrap().is_empty());
    let exact = d.books.offer(&t, "ann");
    let told = d.enter("ann", &ask()).unwrap_err();
    assert!(
        told.contains(&format!("exactly {} COIN", t.amount(exact))),
        "{told}"
    );
    assert!(told.contains("0x4444444444444444444444444444444444444444"));
    assert_eq!(d.enter("ann", &ask()).unwrap_err(), told);
    assert_ne!(d.books.offer(&t, "bob"), exact);
    assert!(
        exact > t.price && exact - t.price < 10u128.pow(16),
        "less than 0.01"
    );

    n.pay(TOKEN, WALLET, exact);
    assert_eq!(d.books.follow(&n, &t, 0).unwrap().len(), 1);
    // Looking at the same blocks again counts nothing.
    d.books
        .db
        .execute("UPDATE looked SET block = 0", [])
        .unwrap();
    assert!(d.books.follow(&n, &t, 0).unwrap().is_empty());
    assert!(d.enter("bob", &ask()).is_err());
    d.enter("ann", &ask()).unwrap();
    d.give_back("ann", &ask());
    d.enter("ann", &ask()).unwrap();
    d.enter("ann", &ask()).unwrap();
    assert_eq!(d.enter("ann", &ask()).unwrap_err(), told);
    // The same amount can be sent again for the next pack.
    n.pay(TOKEN, WALLET, exact);
    d.books.follow(&n, &t, 0).unwrap();
    assert_eq!(d.books.claim(&t, "ann").unwrap(), 2);
    assert_eq!(d.books.claim(&t, "ann").unwrap(), 0);
}

#[test]
fn wrong_payments_give_nothing() {
    let n = Pretend::new();
    let t = terms(&n);
    let mut d = door("wrong", t.clone());
    d.books.follow(&n, &t, 0).unwrap();
    let exact = d.books.offer(&t, "ann");
    n.pay(OTHER, WALLET, exact); // another coin with the same name
    n.pay(TOKEN, PAYER, exact); // to somebody else
    assert!(d.books.follow(&n, &t, 0).unwrap().is_empty());
    n.pay(TOKEN, WALLET, t.price); // without the last digits
    n.pay(TOKEN, WALLET, exact + 1);
    let seen = d.books.follow(&n, &t, 0).unwrap();
    assert!(seen.len() == 2 && seen[0].payer == PAYER);
    assert!(d.enter("ann", &ask()).is_err());
}

/// People who only look cost nothing and are in nobody's way.
#[test]
fn many_strangers_cannot_stop_a_buyer() {
    let n = Pretend::new();
    let t = terms(&n);
    let mut d = door("many", t.clone());
    d.books.follow(&n, &t, 0).unwrap();
    for i in 0..20_000 {
        assert!(d.enter(&format!("stranger {i}"), &ask()).is_err());
    }
    let rows = |table: &str| -> i64 {
        let ask = format!("SELECT count(*) FROM {table}");
        d.books.db.query_row(&ask, [], |r| r.get(0)).unwrap()
    };
    assert_eq!(rows("visitors") + rows("payments"), 0);
    n.pay(TOKEN, WALLET, d.books.offer(&t, "ann"));
    d.books.follow(&n, &t, 0).unwrap();
    d.enter("ann", &ask()).unwrap();
}

#[test]
fn a_payment_counts_after_a_restart_and_a_new_price() {
    let n = Pretend::new();
    let t = terms(&n);
    let place = file("again");
    let mut old = Books::open(&place).unwrap();
    old.agree(&t, 1).unwrap();
    old.follow(&n, &t, 0).unwrap();
    let exact = old.offer(&t, "ann");
    drop(old);
    n.pay(TOKEN, WALLET, exact);
    let dearer = Terms::new(&n, "worker", TOKEN, WALLET, "9", 1).unwrap();
    let mut new = Books::open(&place).unwrap();
    new.agree(&dearer, 2).unwrap();
    new.follow(&n, &dearer, 0).unwrap();
    assert_eq!(new.claim(&dearer, "ann").unwrap(), 2, "as agreed then");
    // Another worker with the same wallet does not get it, too.
    let other = Terms {
        worker: "other".into(),
        ..t
    };
    new.agree(&other, 3).unwrap();
    assert_eq!(new.claim(&other, "ann").unwrap(), 0);
}

#[test]
fn a_payment_waits_for_some_blocks_and_older_ones_do_not_count() {
    let n = Pretend::new();
    let t = terms(&n);
    let mut d = door("wait", t.clone());
    let exact = d.books.offer(&t, "ann");
    n.pay(TOKEN, WALLET, exact);
    assert!(d.books.follow(&n, &t, 0).unwrap().is_empty());
    n.pay(TOKEN, WALLET, exact);
    assert!(d.books.follow(&n, &t, 50).unwrap().is_empty());
    *n.newest.borrow_mut() += 50;
    assert_eq!(d.books.follow(&n, &t, 50).unwrap().len(), 1);
}

#[test]
fn wrong_terms_are_refused() {
    let n = Pretend::new();
    let new = |token: &str, wallet: &str, price: &str, answers| {
        Terms::new(&n, "worker", token, wallet, price, answers)
    };
    assert!(new(OTHER, WALLET, "5", 1).is_err(), "no contract there");
    assert!(new(TOKEN, TOKEN, "5", 1).is_err());
    assert!(new(TOKEN, &format!("0x{}", "0".repeat(40)), "5", 1).is_err());
    assert!(new(TOKEN, WALLET, "0", 1).is_err());
    assert!(new(TOKEN, WALLET, "5", 0).is_err());
    assert!(new(TOKEN, WALLET, "5.001", 1).is_err(), "too many places");
    assert!(new(TOKEN, WALLET, "5.25", 1).is_ok());
    let six = Pretend {
        places: 6,
        ..Pretend::new()
    };
    assert!(Terms::new(&six, "worker", TOKEN, WALLET, "5", 1).is_err());
}
