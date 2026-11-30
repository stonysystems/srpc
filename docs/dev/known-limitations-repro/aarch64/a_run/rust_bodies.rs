// Rust-compiled fiber bodies and scheduler for the bare-metal run: each holds
// an f64 across an SRPC fiber switch, reached through FFI as reactor/reactor.rs
// reaches srpc_fiber_yield/srpc_fiber_resume.
#![no_std]
use core::ffi::c_void;
use core::ptr::{read_volatile, write_volatile};
#[repr(C)] pub struct SrpcFiber { _p: [u8; 0] }
unsafe extern "C" {
    fn srpc_fiber_yield(f: *mut SrpcFiber);
    fn srpc_fiber_resume(f: *mut SrpcFiber);
}
static mut IN_A: f64 = 1111.0;
static mut IN_B: f64 = 2222.0;
static mut IN_MAIN: f64 = 3333.0;
#[unsafe(no_mangle)] pub static mut RUST_OUT_A: f64 = 0.0;
#[unsafe(no_mangle)] pub static mut RUST_OUT_B: f64 = 0.0;

#[unsafe(no_mangle)]
pub extern "C" fn rust_body_a(arg: *mut c_void) {
    let v = unsafe { read_volatile(&raw const IN_A) };
    unsafe { srpc_fiber_yield(arg.cast()) };
    unsafe { write_volatile(&raw mut RUST_OUT_A, v) };
}
#[unsafe(no_mangle)]
pub extern "C" fn rust_body_b(arg: *mut c_void) {
    let v = unsafe { read_volatile(&raw const IN_B) };
    unsafe { srpc_fiber_yield(arg.cast()) };
    unsafe { write_volatile(&raw mut RUST_OUT_B, v) };
}
#[unsafe(no_mangle)]
pub extern "C" fn rust_scheduler(a: *mut SrpcFiber, b: *mut SrpcFiber) -> f64 {
    let m = unsafe { read_volatile(&raw const IN_MAIN) };
    unsafe {
        srpc_fiber_resume(a);
        srpc_fiber_resume(b);
        srpc_fiber_resume(a);
        srpc_fiber_resume(b);
    }
    m
}
