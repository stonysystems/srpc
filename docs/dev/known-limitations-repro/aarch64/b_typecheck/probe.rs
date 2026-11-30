// Type-level probe: the exact SRPC address-parameter types against core's
// CStr::as_ptr() (CString::as_ptr resolves to the same method via Deref).
#![no_std]
#![allow(dead_code, non_camel_case_types)]
use core::ffi::CStr;

// Copied signatures (rpc/server.rs:992, rpc/client.rs:1661, rpc/client.rs:176).
pub type c_char = i8;
pub struct Server;
pub struct Client;
impl Server { pub unsafe fn start(&mut self, _bind_addr: *const i8) -> i32 { 0 } }
impl Client { pub fn connect(&self, _addr: *const i8, _client: bool) -> i32 { 0 } }

#[cfg(not(cast_only))]
pub fn uncast(server: &mut Server, client: &Client, address: &CStr) -> i32 {
    // The book's chapter-1 shape (docs/srpc-book.md:157, :163).
    let a = unsafe { server.start(address.as_ptr()) };
    let b = client.connect(address.as_ptr(), true);
    // The tests' c"..." shape (e.g. tests/client_pool_rust.rs:57).
    let c = client.connect(c"127.0.0.1:1".as_ptr(), true);
    a + b + c
}

pub fn cast(server: &mut Server, client: &Client, address: &CStr) -> i32 {
    // The book's portable shape (docs/srpc-book.md:1787, :2128).
    let a = unsafe { server.start(address.as_ptr().cast()) };
    let b = client.connect(address.as_ptr().cast(), true);
    a + b
}
