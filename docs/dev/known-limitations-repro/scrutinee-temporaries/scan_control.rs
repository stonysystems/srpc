// Positive control for scan_heads.py: text only, never compiled. Each line marked
// "HIT" must be reported as a guard-producing head outside test code; the string, the
// comment and the guard-free head must not be, and the head in the test module is
// reported as "test". run.sh compares the scanner's rows with these marks.
fn a(m: &Mutex<Option<u32>>, c: &RefCell<Vec<u32>>) {
    if let Some(x) = m          // HIT multi-line if-let
        .lock()
        .unwrap()
        .as_ref()
    {
        use_it(x);
    } else if let Some(y) = c.borrow().first() {   // HIT else-if-let
        use_it(y);
    }
    let f = |v: u32| match c.borrow_mut().get_mut(0) {   // HIT match inside a closure
        Some(z) => *z = v,
        None => {}
    };
    let Some(w) = m.lock().unwrap().clone() else { return; };   // HIT let-else
    while let Some(q) = c.borrow_mut().pop() { use_it(q); }     // HIT while-let
    for e in c.borrow().iter() { use_it(e); }                   // HIT for
    let s = "if let Some(x) = m.lock() {";                      // not a head: a string
    // if let Some(x) = m.lock().unwrap() {                     // not a head: a comment
    let t = if let Some(k) = opt { k } else { 0 };              // a head with no guard
    let u = match rw.read().unwrap().get(&1) { Some(v) => *v, None => 0 };  // HIT RwLock read
    if let Some(r) = lock(&jh).take() { use_it(r); }            // HIT Lion's free fn lock()
}
#[cfg(test)]
mod tests {
    fn t(m: &Mutex<u32>) { if let Ok(g) = m.lock() { } }       // reported as test
}
