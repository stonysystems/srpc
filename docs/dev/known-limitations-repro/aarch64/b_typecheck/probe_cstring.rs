// The book's chapter-1 shape verbatim (docs/srpc-book.md:147, 157, 163), with
// alloc's CString, against the exact SRPC parameter types.
#![no_std]
#![allow(dead_code)]
extern crate alloc;
use alloc::ffi::CString;
pub struct Server;
pub struct Client;
impl Server { pub unsafe fn start(&mut self, _bind_addr: *const i8) -> i32 { 0 } }
impl Client { pub fn connect(&self, _addr: *const i8, _client: bool) -> i32 { 0 } }
#[cfg(not(cast_only))]
pub fn book_ch1(mut server: Server, client: Client) {
    let address = CString::new("inmemory://double").unwrap();
    assert_eq!(unsafe { server.start(address.as_ptr()) }, 0);
    assert_eq!(client.connect(address.as_ptr(), true), 0);
}
pub fn book_portable(mut server: Server, client: Client) {
    let address = CString::new("127.0.0.1:0").unwrap();
    assert_eq!(unsafe { server.start(address.as_ptr().cast()) }, 0);
    assert_eq!(client.connect(address.as_ptr().cast(), true), 0);
}
