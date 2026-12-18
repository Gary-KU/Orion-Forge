//! Only zed-async-tar's Unix extraction path needs this API. Both versions of
//! set operate on the link itself, and propagate the original I/O error.
#![forbid(unsafe_code)]

pub use xattr_current::set;
