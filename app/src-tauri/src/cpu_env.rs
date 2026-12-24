//! Windows: `OPENSSL_ia32cap` must not stop Prism from starting (#495).
//!
//! The variable tells OpenSSL which CPU instructions to use; people set it to get old programs
//! running. AWS-LC, the crypto library in Prism, reads it too, but ends the process ("Fatal
//! Error: HW capability found…, but HW capability requested…") when it names one the CPU doesn't
//! have. That happens before `main`, so the variable is put aside earlier still: the C runtime
//! runs the initializers in `.CRT$XC*` in the order of their names, and AWS-LC's is `.CRT$XCU`.
//! AWS-LC then uses what the CPU really has. [`restore`] gives the variable back in `main`, for
//! the programs Prism starts (yt-dlp has an OpenSSL of its own).

use std::cell::UnsafeCell;
use std::ffi::{OsString, c_char, c_int};
use std::os::windows::ffi::OsStringExt;

const NAME: &std::ffi::CStr = c"OPENSSL_ia32cap";
const MAX: usize = 512;

struct Saved(UnsafeCell<([u16; MAX], usize)>);

// Written once before `main`, while the process has one thread, and only read afterwards.
unsafe impl Sync for Saved {}

static SAVED: Saved = Saved(UnsafeCell::new(([0; MAX], 0)));

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetEnvironmentVariableW(name: *const u16, buffer: *mut u16, size: u32) -> u32;
}

unsafe extern "C" {
    /// The C runtime's own copy of the environment is the one AWS-LC reads. An empty value
    /// removes the variable, from that copy and from the process.
    fn _putenv_s(name: *const c_char, value: *const c_char) -> c_int;
}

#[used]
#[unsafe(link_section = ".CRT$XCT")]
static PUT_ASIDE: extern "C" fn() = put_aside;

extern "C" fn put_aside() {
    let mut name = [0u16; 32];
    for (to, from) in name.iter_mut().zip(NAME.to_bytes()) {
        *to = u16::from(*from);
    }
    // SAFETY: the only thread there is, before `main`; the buffers are as long as stated.
    unsafe {
        let (buffer, len) = &mut *SAVED.0.get();
        let n = GetEnvironmentVariableW(name.as_ptr(), buffer.as_mut_ptr(), MAX as u32) as usize;
        if n == 0 {
            return;
        }
        *len = if n < MAX { n } else { 0 };
        _putenv_s(NAME.as_ptr(), c"".as_ptr());
    }
}

/// Gives the variable back, first thing in `main`.
pub fn restore() {
    // SAFETY: nothing writes to it any more, and no other thread runs yet.
    unsafe {
        let (buffer, len) = &*SAVED.0.get();
        if *len > 0 {
            std::env::set_var("OPENSSL_ia32cap", OsString::from_wide(&buffer[..*len]));
        }
    }
}
