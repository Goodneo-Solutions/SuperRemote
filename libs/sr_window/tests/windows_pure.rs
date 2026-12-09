//! Runs the tests of the Windows code's pure parts on every platform: the file is part of
//! the library only on Windows, so it is included here as it is.

#![allow(dead_code)]

#[path = "../src/windows/pure.rs"]
mod pure;
