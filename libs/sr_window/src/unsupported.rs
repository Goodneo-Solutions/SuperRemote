//! Not built yet: this platform captures no single window.

use super::{Frame, WindowId, WindowInfo};
use std::{io, time::Duration};

fn no<T>() -> io::Result<T> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "single windows are not captured on this platform",
    ))
}

pub fn supported() -> bool {
    false
}

pub fn list() -> io::Result<Vec<WindowInfo>> {
    no()
}

pub fn info(_id: WindowId) -> Option<WindowInfo> {
    None
}

pub fn focus(_id: WindowId) -> io::Result<()> {
    no()
}

pub fn resize(_id: WindowId, _width: u32, _height: u32) -> io::Result<()> {
    no()
}

pub fn move_to(_id: WindowId, _x: i32, _y: i32) -> io::Result<()> {
    no()
}

pub struct Capturer;

impl Capturer {
    pub fn new(_id: WindowId, _fps: u32) -> io::Result<Self> {
        no()
    }

    pub fn size(&self) -> (usize, usize) {
        (0, 0)
    }

    pub fn frame(&mut self, _timeout: Duration) -> io::Result<Frame<'_>> {
        no()
    }
}
