// The Rust side of K162's probe: runs scrutinee.rs as rustc builds it (edition 2021,
// the edition of srpc and of Lion's crates) and prints one "scenario event" line per
// probe_note call, the format cpp_main.cc prints for the generated C++.
#[allow(dead_code, unused_imports, unused_parens, unused_variables, unused_mut)]
#[path = "scrutinee.rs"]
mod s;

#[no_mangle]
pub extern "C" fn probe_note(scenario: u32, event: u32) {
    println!("{} {}", scenario, event);
}

fn main() {
    s::run();
}
