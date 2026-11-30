// K162: is a borrow or Drop temporary created in an if-let, match, while-let, let-else
// or for head still alive while the arm (or the else block) runs? This one file is
// built twice: by rustc (rust_main.rs includes it) and by the pinned transpiler, whose
// module cpp_main.cc imports. Each scenario reports through probe_note(scenario, event):
//   event 0      the cell could be borrowed again inside the arm: the borrow was released
//   event 1      it could not: the borrow from the head was still held
//   event 2      the arm ran (Drop ledger)
//   event 3      the Drop temporary from the head was dropped (Drop ledger)
//   1000 + v     a value the arm read, to show it read the right data
// run.sh joins each scenario's events into one line per language (MANIFEST.md).
use std::cell::RefCell;

extern "C" {
    fn probe_note(scenario: u32, event: u32);
}
pub fn note(scenario: u32, event: u32) {
    unsafe { probe_note(scenario, event) }
}

thread_local! {
    static TABLE: RefCell<Option<u8>> = RefCell::new(None);
    static CTX: RefCell<Option<(u32, u32, u32)>> = RefCell::new(None);
}

fn held_mut(r: &RefCell<Option<u8>>) -> u32 {
    if r.try_borrow_mut().is_err() { 1 } else { 0 }
}

pub fn seed() {
    TABLE.with(|r| {
        *r.borrow_mut() = Some(1);
    });
    CTX.with(|c| *c.borrow_mut() = Some((5, 6, 7)));
}

// S1: the guard is an intermediate of the head's call chain (the readiness.rs:51 shape
// with Option::as_mut in place of HashMap::get_mut; S11 has the get_mut form).
pub fn chain_iflet() {
    TABLE.with(|r| {
        if let Some(f) = r.borrow_mut().as_mut() {
            *f |= 2;
            note(1, held_mut(r));
        }
    });
}

// S2: the same head, else branch (Rust 2021 keeps the head's temporaries through else).
pub fn chain_iflet_else(other: &RefCell<Option<u8>>) {
    if let Some(f) = other.borrow_mut().as_mut() {
        *f |= 4;
        note(2, 2);
    } else {
        note(2, held_mut(other));
    }
}

// S3: match over a shared borrow; the arm asks for a mutable one.
pub fn chain_match() {
    TABLE.with(|r| {
        match r.borrow().as_ref() {
            Some(v) => {
                note(3, 1000 + *v as u32);
                note(3, held_mut(r));
            }
            None => note(3, 1099),
        }
    });
}

// S4: while-let; the guard should live for the whole iteration.
pub fn chain_whilelet() {
    let q: RefCell<Option<u32>> = RefCell::new(Some(2));
    let mut n = 0u32;
    while let Some(x) = q.borrow_mut().take() {
        note(4, 1000 + x);
        note(4, if q.try_borrow_mut().is_err() { 1 } else { 0 });
        n += 1;
        if n > 5 {
            break;
        }
    }
}

// S5, control: the pattern binds the guard itself (the readiness.rs:31 shape), so the
// guard is a named binding in both languages.
pub fn bound_iflet() {
    TABLE.with(|r| {
        if let Ok(mut g) = r.try_borrow_mut() {
            *g = Some(9);
            note(5, if r.try_borrow().is_err() { 1 } else { 0 });
        }
    });
}

// S6: let-else; Rust drops the head's temporaries before the else block too.
pub fn chain_letelse(other: &RefCell<Option<u8>>) -> u32 {
    let Some(v) = other.borrow().as_ref().copied() else {
        note(6, held_mut(other));
        return 0;
    };
    v as u32
}

// S7: for over a RefCell borrow inside a method (reactor/reactor.rs:771 and :779).
pub struct Holder {
    pub events_: RefCell<Option<u32>>,
}
impl Holder {
    pub fn walk(&self) {
        for e in self.events_.borrow().iter() {
            note(7, 1000 + *e);
            note(7, if self.events_.try_borrow_mut().is_err() { 1 } else { 0 });
        }
    }
}

// S8: the same loop in a trait impl, as WaitAll's is, called directly and through dyn.
pub trait Walk {
    fn walk2(&self);
}
pub struct TraitHolder {
    pub events_: RefCell<Option<u32>>,
}
impl Walk for TraitHolder {
    fn walk2(&self) {
        for e in self.events_.borrow().iter() {
            note(8, 1000 + *e);
            note(8, if self.events_.try_borrow_mut().is_err() { 1 } else { 0 });
        }
    }
}
pub fn walk_dyn(w: &dyn Walk) {
    w.walk2();
}

// S9 and S10, the Drop ledger: when does a plain Drop temporary in the head die?
pub struct Tracker {
    pub id: u32,
}
impl Drop for Tracker {
    fn drop(&mut self) {
        note(self.id, 3);
    }
}
impl Tracker {
    pub fn get(&self) -> Option<u32> {
        Some(self.id)
    }
}
pub fn mk(id: u32) -> Tracker {
    Tracker { id: id }
}
pub fn drop_order() {
    if let Some(v) = mk(9).get() {
        note(v, 2);
    }
    match mk(10).get() {
        Some(v) => note(v, 2),
        None => {}
    }
}

// S11: the head of lion-reactor/src/readiness.rs:51, :59, :79 and :87, inside
// LocalKey::with; the arm writes through the reference. Table stands in for the
// HashMap (a single-file program cannot import the transpiler's container ports).
pub struct Table {
    pub v: Option<u8>,
}
impl Table {
    pub fn get_mut(&mut self, k: &u64) -> Option<&mut u8> {
        if *k == 1 { self.v.as_mut() } else { None }
    }
}

thread_local! {
    static READINESS: RefCell<Table> = RefCell::new(Table { v: Some(0) });
}

pub fn mark(k: u64) {
    READINESS.with(|r| {
        if let Some(f) = r.borrow_mut().get_mut(&k) {
            *f |= 1;
            note(11, if r.try_borrow().is_err() { 1 } else { 0 });
        }
    });
}

pub fn value() -> u32 {
    READINESS.with(|r| r.borrow().v.unwrap_or(0) as u32)
}

// S12: the head of lion-executor/src/tls.rs:216, a tuple pattern over a shared borrow.
pub fn tuple_iflet() {
    CTX.with(|c| {
        if let Some((_, b, _)) = c.borrow().as_ref() {
            note(12, 1000 + *b);
            note(12, if c.try_borrow_mut().is_err() { 1 } else { 0 });
        }
    });
}

pub fn run() {
    seed();
    chain_iflet();
    let empty: RefCell<Option<u8>> = RefCell::new(None);
    chain_iflet_else(&empty);
    chain_match();
    chain_whilelet();
    bound_iflet();
    chain_letelse(&empty);
    let h = Holder { events_: RefCell::new(Some(3)) };
    h.walk();
    let t = TraitHolder { events_: RefCell::new(Some(4)) };
    t.walk2();
    walk_dyn(&t);
    drop_order();
    mark(1);
    note(11, 1000 + value());
    tuple_iflet();
    note(0, 1);
}
