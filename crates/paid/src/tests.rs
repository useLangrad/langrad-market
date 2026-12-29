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
    PaidDoor {
        books: Books::open(&file(name)).unwrap(),
        terms: t,
        open: Open::new(100),
        clock: || 1_000_000,
        random: || 41,
    }
}

#[test]
fn pay_once_get_the_pack_once() {
    let n = Pretend::new();
    let t = terms(&n);
    assert_eq!(t.line(), "5 COIN for 2 answers");
    let mut d = door("once", t.clone());
    assert!(d.books.follow(&n, &t, 0, 1_000_000).unwrap().is_empty());
    let told = d.enter("ann", &ask()).unwrap_err();
    assert!(told.contains("Send exactly 5.000000042 COIN"), "{told}");
    assert!(told.contains("0x4444444444444444444444444444444444444444"));
    // Asking again does not change the amount; another visitor gets another.
    assert_eq!(d.enter("ann", &ask()).unwrap_err(), told);
    assert!(!d.enter("bob", &ask()).unwrap_err().contains("5.000000042 "));

    n.pay(TOKEN, WALLET, 5_000_000_042_000_000_000);
    let news = d.books.follow(&n, &t, 0, 1_000_000).unwrap();
    assert!(matches!(&news[..], [News::Paid { visitor, .. }] if visitor == "ann"));
    // Looking at the same blocks again counts nothing.
    d.books
        .0
        .execute("UPDATE looked SET block = 0", [])
        .unwrap();
    assert!(d.books.follow(&n, &t, 0, 1_000_000).unwrap().is_empty());
    assert_eq!(d.books.left("worker", "ann").unwrap(), 2);
    assert!(d.enter("bob", &ask()).is_err());
    d.enter("ann", &ask()).unwrap();
    d.give_back("ann", &ask());
    d.enter("ann", &ask()).unwrap();
    d.enter("ann", &ask()).unwrap();
    assert!(d.enter("ann", &ask()).is_err());
}

#[test]
fn wrong_payments_give_nothing() {
    let n = Pretend::new();
    let t = terms(&n);
    let mut d = door("wrong", t.clone());
    d.books.follow(&n, &t, 0, 1_000_000).unwrap();
    let _ = d.enter("ann", &ask());
    let exact = 5_000_000_042_000_000_000;
    n.pay(OTHER, WALLET, exact); // another coin with the same name
    n.pay(TOKEN, PAYER, exact); // to somebody else
    assert!(d.books.follow(&n, &t, 0, 1_000_000).unwrap().is_empty());
    n.pay(TOKEN, WALLET, 5_000_000_000_000_000_000); // without the last digits
    let news = d.books.follow(&n, &t, 0, 1_000_000).unwrap();
    assert!(matches!(&news[..], [News::Unknown { payer, .. }] if payer == PAYER));
    n.pay(TOKEN, WALLET, exact); // too late
    let news = d.books.follow(&n, &t, 0, 1_000_000 + OFFER + 1).unwrap();
    assert!(matches!(&news[..], [News::Unknown { .. }]));
    assert_eq!(d.books.left("worker", "ann").unwrap(), 0);
}

#[test]
fn a_payment_waits_for_some_blocks_and_older_ones_do_not_count() {
    let n = Pretend::new();
    let t = terms(&n);
    n.pay(TOKEN, WALLET, 5_000_000_042_000_000_000);
    let mut d = door("wait", t.clone());
    let _ = d.enter("ann", &ask());
    d.books.follow(&n, &t, 0, 1_000_000).unwrap();
    assert_eq!(d.books.left("worker", "ann").unwrap(), 0);
    n.pay(TOKEN, WALLET, 5_000_000_042_000_000_000);
    assert!(d.books.follow(&n, &t, 50, 1_000_000).unwrap().is_empty());
    *n.newest.borrow_mut() += 50;
    assert_eq!(d.books.follow(&n, &t, 50, 1_000_000).unwrap().len(), 1);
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
    let t = new(TOKEN, WALLET, "5.001", 1).unwrap();
    let b = Books::open(&file("terms")).unwrap();
    assert!(b.offer(&t, "ann", 1, 1).is_err(), "too many places");
    // A token with six places, such as a dollar coin, works, too.
    let six = Pretend {
        places: 6,
        ..Pretend::new()
    };
    let t = Terms::new(&six, "worker", TOKEN, WALLET, "0.5", 1).unwrap();
    assert_eq!(t.amount(b.offer(&t, "ann", 1, 41).unwrap()), "0.500042");
}
