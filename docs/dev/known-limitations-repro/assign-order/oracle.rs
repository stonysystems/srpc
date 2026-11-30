// K161, the Rust oracle for shapes.rs: built by rustc, it calls each function with the
// inputs driver.cc builds and prints what it returns (2, 2 and 7).
// Usage: oracle <for-vec|for-hashmap|iflet-box>

#![allow(dead_code)] // shapes.rs's `value` fields are never read

mod shapes;

use shapes::*;
use std::collections::HashMap;

fn leaf(v: i32) -> Node {
    Node { value: v, kids: Vec::new() }
}

fn with_kids(v: i32) -> Node {
    Node { value: v, kids: vec![leaf(v * 10 + 1), leaf(v * 10 + 2)] }
}

fn main() {
    let which = std::env::args().nth(1).unwrap_or_default();
    match which.as_str() {
        "for-vec" => {
            let v = vec![with_kids(1), with_kids(2)];
            println!("for-vec: {}", for_vec(v));
        }
        "for-hashmap" => {
            let mut inner = HashMap::new();
            inner.insert(1, H { value: 1, inner: HashMap::new() });
            inner.insert(2, H { value: 2, inner: HashMap::new() });
            // One outer entry, so the iteration order cannot matter.
            let mut outer = HashMap::new();
            outer.insert(10, H { value: 10, inner });
            println!("for-hashmap: {}", for_hashmap(outer));
        }
        "iflet-box" => {
            let t = Tree::Node(Box::new(Tree::Leaf(7)));
            println!("iflet-box: {}", iflet_box(t));
        }
        _ => {
            eprintln!("usage: oracle <for-vec|for-hashmap|iflet-box>");
            std::process::exit(2);
        }
    }
}
