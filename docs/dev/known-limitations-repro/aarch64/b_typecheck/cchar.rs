#![no_std]
// Prints the size/signedness of core::ffi::c_char at compile time via a type error.
pub fn f() { let _x: () = 0 as core::ffi::c_char; }
