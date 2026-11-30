// K161, transpiled group: three assignments whose right side lives inside what the left
// side owns. In Rust the right side is evaluated before the old value is dropped, so each
// function returns a value (oracle.rs, built by rustc, prints them). run.sh also gives
// this file to the pinned transpiler as module k161_shapes (driver.cc calls it), where
// each assignment runs an operator that frees the left side's storage first.

use std::collections::HashMap;

pub struct Node {
    pub value: i32,
    pub kids: Vec<Node>,
}

pub struct H {
    pub value: i32,
    pub inner: HashMap<i32, H>,
}

pub enum Tree {
    Leaf(i32),
    Node(Box<Tree>),
}

// for-vec: `for x in v` over a named Vec becomes a C++ loop over `v` in place
// (rusty::for_in), so `v = x.kids` frees the buffer that holds `x` before reading it.
pub fn for_vec(mut v: Vec<Node>) -> usize {
    for x in v {
        v = x.kids;
        return v.len();
    }
    0
}

// for-hashmap: the same loop over a HashMap; in C++ the assignment is the copy
// assignment of hashbrown's RawTable.
pub fn for_hashmap(mut m: HashMap<i32, H>) -> usize {
    for (_, x) in m {
        m = x.inner;
        return m.len();
    }
    0
}

// iflet-box: a value moved out of a Box that the left side owns; in C++ the generated
// enum's std::variant assignment destroys that Box before it reads the value.
pub fn iflet_box(mut t: Tree) -> i32 {
    if let Tree::Node(b) = t {
        t = *b;
    }
    match t {
        Tree::Leaf(x) => x,
        Tree::Node(_) => -1,
    }
}
