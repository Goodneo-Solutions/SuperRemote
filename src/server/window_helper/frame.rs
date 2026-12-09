//! The shared memory of one window capture: what the helper writes and the device's process
//! reads.
//!
//! ```text
//!  0  u32  magic "SRWF"
//!  4  u32  version (1)
//!  8  u64  sequence: odd while a frame is being written, even otherwise; 0 = no frame yet
//! 16  u32  width of the frame, pixels
//! 20  u32  height of the frame, pixels
//! 24  u32  stride: bytes a row (always width * 4)
//! 28  u32  state: 0 capturing, 1 the window is gone, 2 the window was resized, 3 failed
//! 32  u32  after "resized": the window's new width
//! 36  u32  after "resized": the window's new height
//! 64  ...  the rows, BGRA, top row first
//! ```
//!
//! A region is made for the size the window has when its capture starts. A window that takes
//! another size ends the capture ("resized"); the next capture has a region of the new size.
//!
//! The reader never takes a torn frame: it copies the rows out and keeps them only if the
//! sequence was even and the same before and after the copy. It trusts nothing the region
//! says beyond the region's own length.

use std::{
    io,
    sync::atomic::{AtomicU32, AtomicU64, Ordering},
};

pub const MAGIC: u32 = u32::from_le_bytes(*b"SRWF");
pub const VERSION: u32 = 1;
/// Where the rows start.
pub const HEADER_LEN: usize = 64;
/// The longest side a frame may have.
pub const MAX_SIDE: u32 = 32768;

const AT_MAGIC: usize = 0;
const AT_VERSION: usize = 4;
const AT_SEQUENCE: usize = 8;
const AT_WIDTH: usize = 16;
const AT_HEIGHT: usize = 20;
const AT_STRIDE: usize = 24;
const AT_STATE: usize = 28;
const AT_NEW_WIDTH: usize = 32;
const AT_NEW_HEIGHT: usize = 36;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum State {
    Capturing = 0,
    Gone = 1,
    Resized = 2,
    Failed = 3,
}

/// What a read found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read {
    /// A new frame of this size was copied out.
    Frame { width: usize, height: usize },
    /// No frame since the last one taken.
    Unchanged,
    /// A frame was being written; nothing was taken.
    Busy,
    /// The window is gone.
    Gone,
    /// The window now has this size.
    Resized { width: u32, height: u32 },
    /// The capture failed.
    Failed,
    /// The region does not hold what this layout says.
    Invalid,
}

/// The bytes a region for frames of this size needs, or `None` for a size no frame has.
pub fn region_len(width: usize, height: usize) -> Option<usize> {
    if width == 0 || height == 0 || width > MAX_SIDE as usize || height > MAX_SIDE as usize {
        return None;
    }
    width
        .checked_mul(4)?
        .checked_mul(height)?
        .checked_add(HEADER_LEN)
}

/// A mapped region. It does not own the memory.
pub struct Region {
    base: *mut u8,
    len: usize,
}

// The fields are only reached through atomics and raw copies.
unsafe impl Send for Region {}

impl Region {
    /// # Safety
    /// `base` points to `len` bytes that stay mapped, readable and writable, for as long as
    /// the `Region` is used.
    pub unsafe fn new(base: *mut u8, len: usize) -> io::Result<Self> {
        if base.is_null() || len < HEADER_LEN || base as usize % 8 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not a window frame region",
            ));
        }
        Ok(Self { base, len })
    }

    fn u32_at(&self, at: usize) -> &AtomicU32 {
        debug_assert!(at % 4 == 0 && at + 4 <= HEADER_LEN);
        // SAFETY: inside the header, which `new` checked, and aligned.
        unsafe { &*(self.base.add(at) as *const AtomicU32) }
    }

    fn sequence(&self) -> &AtomicU64 {
        // SAFETY: as above; offset 8 of a base aligned to 8.
        unsafe { &*(self.base.add(AT_SEQUENCE) as *const AtomicU64) }
    }

    /// The bytes the region has for rows.
    pub fn capacity(&self) -> usize {
        self.len - HEADER_LEN
    }

    // --- the writer (the helper) ---

    /// Makes an empty region for frames of `width` x `height`.
    pub fn init(&self, width: usize, height: usize) -> io::Result<()> {
        match region_len(width, height) {
            Some(need) if need <= self.len => {}
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the region is too small for the window",
                ))
            }
        }
        self.sequence().store(0, Ordering::SeqCst);
        self.u32_at(AT_WIDTH).store(width as u32, Ordering::SeqCst);
        self.u32_at(AT_HEIGHT).store(height as u32, Ordering::SeqCst);
        self.u32_at(AT_STRIDE)
            .store(width as u32 * 4, Ordering::SeqCst);
        self.u32_at(AT_STATE)
            .store(State::Capturing as u32, Ordering::SeqCst);
        self.u32_at(AT_NEW_WIDTH).store(0, Ordering::SeqCst);
        self.u32_at(AT_NEW_HEIGHT).store(0, Ordering::SeqCst);
        self.u32_at(AT_VERSION).store(VERSION, Ordering::SeqCst);
        self.u32_at(AT_MAGIC).store(MAGIC, Ordering::SeqCst);
        Ok(())
    }

    /// Writes one frame: `height` rows of `stride` bytes in `data`, of which `width * 4` are
    /// the picture. `false` (nothing written) when the frame is not of the region's size.
    pub fn write_frame(&self, data: &[u8], width: usize, height: usize, stride: usize) -> bool {
        let row = width * 4;
        if width != self.u32_at(AT_WIDTH).load(Ordering::Relaxed) as usize
            || height != self.u32_at(AT_HEIGHT).load(Ordering::Relaxed) as usize
            || stride < row
            || height == 0
            || data.len() < stride * (height - 1) + row
            || row * height > self.capacity()
        {
            return false;
        }
        let sequence = self.sequence();
        // Odd: a reader that sees this, or sees the number change, takes nothing.
        sequence.fetch_add(1, Ordering::SeqCst);
        // SAFETY: the rows fit in the region (checked above) and in `data`.
        unsafe {
            let rows = self.base.add(HEADER_LEN);
            if stride == row {
                std::ptr::copy_nonoverlapping(data.as_ptr(), rows, row * height);
            } else {
                for y in 0..height {
                    std::ptr::copy_nonoverlapping(
                        data.as_ptr().add(y * stride),
                        rows.add(y * row),
                        row,
                    );
                }
            }
        }
        sequence.fetch_add(1, Ordering::SeqCst);
        true
    }

    /// Ends the capture. `size` is the window's new size after `State::Resized`.
    pub fn end(&self, state: State, size: (usize, usize)) {
        self.u32_at(AT_NEW_WIDTH)
            .store(size.0.min(u32::MAX as usize) as u32, Ordering::SeqCst);
        self.u32_at(AT_NEW_HEIGHT)
            .store(size.1.min(u32::MAX as usize) as u32, Ordering::SeqCst);
        self.u32_at(AT_STATE).store(state as u32, Ordering::SeqCst);
    }

    // --- the reader (the device's process) ---

    /// Whether the region was made by `init`, and for frames of which size.
    pub fn check(&self) -> io::Result<(usize, usize)> {
        let invalid = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_owned());
        if self.u32_at(AT_MAGIC).load(Ordering::SeqCst) != MAGIC
            || self.u32_at(AT_VERSION).load(Ordering::SeqCst) != VERSION
        {
            return Err(invalid("not a window frame region of this version"));
        }
        let width = self.u32_at(AT_WIDTH).load(Ordering::SeqCst) as usize;
        let height = self.u32_at(AT_HEIGHT).load(Ordering::SeqCst) as usize;
        match region_len(width, height) {
            Some(need) if need <= self.len => Ok((width, height)),
            _ => Err(invalid("the region is smaller than its frames")),
        }
    }

    /// Takes the frame written since the one numbered `last`, into `out`. `out` holds a whole
    /// frame only after `Read::Frame`.
    pub fn read_frame(&self, last: &mut u64, out: &mut Vec<u8>) -> Read {
        self.read_frame_with(last, out, || {})
    }

    /// `read_frame`; `after_copy` runs between the copy and the second look at the sequence.
    fn read_frame_with(&self, last: &mut u64, out: &mut Vec<u8>, after_copy: impl FnOnce()) -> Read {
        let before = self.sequence().load(Ordering::SeqCst);
        if before == *last || before == 0 {
            // Nothing new to take: now the end of the capture counts.
            return match self.u32_at(AT_STATE).load(Ordering::SeqCst) {
                s if s == State::Capturing as u32 => Read::Unchanged,
                s if s == State::Gone as u32 => Read::Gone,
                s if s == State::Resized as u32 => Read::Resized {
                    width: self.u32_at(AT_NEW_WIDTH).load(Ordering::SeqCst),
                    height: self.u32_at(AT_NEW_HEIGHT).load(Ordering::SeqCst),
                },
                s if s == State::Failed as u32 => Read::Failed,
                _ => Read::Invalid,
            };
        }
        if before % 2 == 1 {
            return Read::Busy;
        }
        let width = self.u32_at(AT_WIDTH).load(Ordering::SeqCst) as usize;
        let height = self.u32_at(AT_HEIGHT).load(Ordering::SeqCst) as usize;
        let stride = self.u32_at(AT_STRIDE).load(Ordering::SeqCst) as usize;
        let len = match region_len(width, height) {
            Some(need) if need <= self.len && stride == width * 4 => need - HEADER_LEN,
            _ => return Read::Invalid,
        };
        out.clear();
        out.reserve(len);
        // SAFETY: `len` bytes after the header are inside the region (checked above), and
        // `out` has room for them. The writer may be changing them: what is copied then is
        // thrown away below.
        unsafe {
            std::ptr::copy_nonoverlapping(self.base.add(HEADER_LEN), out.as_mut_ptr(), len);
            out.set_len(len);
        }
        after_copy();
        if self.sequence().load(Ordering::SeqCst) != before {
            out.clear();
            return Read::Busy;
        }
        *last = before;
        Read::Frame { width, height }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Memory aligned as a mapping is.
    struct Memory(Vec<u64>, usize);

    impl Memory {
        fn new(len: usize) -> Self {
            Self(vec![0u64; len.div_ceil(8)], len)
        }

        fn region(&mut self) -> Region {
            unsafe { Region::new(self.0.as_mut_ptr() as *mut u8, self.1) }.unwrap()
        }

        fn poke_u32(&mut self, at: usize, v: u32) {
            let bytes = unsafe {
                std::slice::from_raw_parts_mut(self.0.as_mut_ptr() as *mut u8, self.1)
            };
            bytes[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
    }

    fn picture(width: usize, height: usize, stride: usize, seed: u8) -> Vec<u8> {
        let mut data = vec![0xEEu8; stride * height];
        for y in 0..height {
            for x in 0..width * 4 {
                data[y * stride + x] = seed.wrapping_add((y * 31 + x) as u8);
            }
        }
        data
    }

    fn tight(data: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
        (0..height)
            .flat_map(|y| data[y * stride..y * stride + width * 4].to_vec())
            .collect()
    }

    #[test]
    fn the_header_is_laid_out_as_documented() {
        let (w, h) = (5usize, 3usize);
        let mut mem = Memory::new(region_len(w, h).unwrap());
        let region = mem.region();
        region.init(w, h).unwrap();
        assert!(region.write_frame(&picture(w, h, 20, 1), w, h, 20));
        region.end(State::Resized, (640, 480));
        let bytes = unsafe { std::slice::from_raw_parts(mem.0.as_ptr() as *const u8, mem.1) };
        let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(&bytes[0..4], b"SRWF");
        assert_eq!(u32_at(4), 1);
        assert_eq!(u64::from_le_bytes(bytes[8..16].try_into().unwrap()), 2);
        assert_eq!((u32_at(16), u32_at(20), u32_at(24)), (5, 3, 20));
        assert_eq!(u32_at(28), State::Resized as u32);
        assert_eq!((u32_at(32), u32_at(36)), (640, 480));
        assert_eq!(&bytes[64..], &picture(w, h, 20, 1)[..]);
    }

    #[test]
    fn a_frame_written_is_the_frame_read() {
        let (w, h) = (7usize, 4usize);
        let mut mem = Memory::new(region_len(w, h).unwrap());
        let region = mem.region();
        region.init(w, h).unwrap();
        assert_eq!(region.check().unwrap(), (w, h));

        let (mut last, mut out) = (0u64, Vec::new());
        // Nothing before the first frame.
        assert_eq!(region.read_frame(&mut last, &mut out), Read::Unchanged);

        // Rows longer than the picture are cut to it.
        let stride = w * 4 + 12;
        let first = picture(w, h, stride, 3);
        assert!(region.write_frame(&first, w, h, stride));
        assert_eq!(
            region.read_frame(&mut last, &mut out),
            Read::Frame { width: w, height: h }
        );
        assert_eq!(out, tight(&first, w, h, stride));
        assert_eq!(last, 2);
        // The same frame is not given twice.
        assert_eq!(region.read_frame(&mut last, &mut out), Read::Unchanged);

        let second = picture(w, h, w * 4, 90);
        assert!(region.write_frame(&second, w, h, w * 4));
        assert_eq!(
            region.read_frame(&mut last, &mut out),
            Read::Frame { width: w, height: h }
        );
        assert_eq!(out, second);
        assert_eq!(last, 4);
    }

    #[test]
    fn a_frame_being_written_is_not_taken() {
        let (w, h) = (6usize, 6usize);
        let mut mem = Memory::new(region_len(w, h).unwrap());
        let region = mem.region();
        region.init(w, h).unwrap();
        let old = picture(w, h, w * 4, 1);
        assert!(region.write_frame(&old, w, h, w * 4));

        // The writer is in the middle of a frame: the sequence is odd.
        region.sequence().fetch_add(1, Ordering::SeqCst);
        let (mut last, mut out) = (0u64, Vec::new());
        assert_eq!(region.read_frame(&mut last, &mut out), Read::Busy);
        assert_eq!(last, 0);
        region.sequence().fetch_add(1, Ordering::SeqCst);
        assert!(matches!(
            region.read_frame(&mut last, &mut out),
            Read::Frame { .. }
        ));
    }

    #[test]
    fn a_frame_replaced_during_the_copy_is_thrown_away() {
        let (w, h) = (8usize, 5usize);
        let mut mem = Memory::new(region_len(w, h).unwrap());
        let region = mem.region();
        let writer = mem.region();
        region.init(w, h).unwrap();
        let old = picture(w, h, w * 4, 1);
        let new = picture(w, h, w * 4, 200);
        assert!(writer.write_frame(&old, w, h, w * 4));

        let (mut last, mut out) = (0u64, Vec::new());
        // A whole new frame lands between the copy and the second look.
        let read = region.read_frame_with(&mut last, &mut out, || {
            assert!(writer.write_frame(&new, w, h, w * 4));
        });
        assert_eq!(read, Read::Busy);
        assert_eq!(last, 0);
        assert!(out.is_empty());

        // The writer starts a frame during the copy and has not finished it.
        let read = region.read_frame_with(&mut last, &mut out, || {
            writer.sequence().fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(read, Read::Busy);
        writer.sequence().fetch_add(1, Ordering::SeqCst);

        assert_eq!(
            region.read_frame(&mut last, &mut out),
            Read::Frame { width: w, height: h }
        );
        assert_eq!(out, new);
    }

    #[test]
    fn frames_of_another_size_are_not_written() {
        let (w, h) = (4usize, 4usize);
        let mut mem = Memory::new(region_len(w, h).unwrap());
        let region = mem.region();
        region.init(w, h).unwrap();
        assert!(!region.write_frame(&picture(5, 4, 20, 0), 5, 4, 20));
        assert!(!region.write_frame(&picture(4, 5, 16, 0), 4, 5, 16));
        // Rows shorter than the picture, and data shorter than the rows.
        assert!(!region.write_frame(&picture(4, 4, 16, 0), 4, 4, 12));
        assert!(!region.write_frame(&picture(4, 4, 16, 0)[..60], 4, 4, 16));
        // The last row may end with the picture.
        let data = picture(4, 4, 24, 9);
        assert!(region.write_frame(&data[..24 * 3 + 16], 4, 4, 24));
        let (mut last, mut out) = (0u64, Vec::new());
        assert!(matches!(
            region.read_frame(&mut last, &mut out),
            Read::Frame { .. }
        ));
        assert_eq!(out, tight(&data, 4, 4, 24));
    }

    #[test]
    fn the_end_of_a_capture_is_told_after_its_last_frame() {
        let (w, h) = (4usize, 2usize);
        let mut mem = Memory::new(region_len(w, h).unwrap());
        let region = mem.region();
        region.init(w, h).unwrap();
        assert!(region.write_frame(&picture(w, h, 16, 0), w, h, 16));
        region.end(State::Resized, (800, 600));
        let (mut last, mut out) = (0u64, Vec::new());
        assert!(matches!(
            region.read_frame(&mut last, &mut out),
            Read::Frame { .. }
        ));
        assert_eq!(
            region.read_frame(&mut last, &mut out),
            Read::Resized {
                width: 800,
                height: 600
            }
        );
        region.end(State::Gone, (0, 0));
        assert_eq!(region.read_frame(&mut last, &mut out), Read::Gone);
        region.end(State::Failed, (0, 0));
        assert_eq!(region.read_frame(&mut last, &mut out), Read::Failed);
    }

    #[test]
    fn a_region_that_lies_is_refused() {
        let (w, h) = (4usize, 4usize);
        let len = region_len(w, h).unwrap();

        // Not a region at all.
        let mut mem = Memory::new(len);
        assert!(mem.region().check().is_err());
        assert!(unsafe { Region::new(std::ptr::null_mut(), len) }.is_err());
        let mut small = Memory::new(HEADER_LEN - 8);
        assert!(unsafe { Region::new(small.0.as_mut_ptr() as *mut u8, small.1) }.is_err());

        // A frame larger than the region.
        let mut mem = Memory::new(len);
        let region = mem.region();
        region.init(w, h).unwrap();
        assert!(region.write_frame(&picture(w, h, 16, 0), w, h, 16));
        mem.poke_u32(AT_HEIGHT, 5);
        let region = mem.region();
        assert!(region.check().is_err());
        let (mut last, mut out) = (0u64, Vec::new());
        assert_eq!(region.read_frame(&mut last, &mut out), Read::Invalid);

        // Sizes that overflow, a stride that is not the width's, an unknown state.
        mem.poke_u32(AT_HEIGHT, u32::MAX);
        mem.poke_u32(AT_WIDTH, u32::MAX);
        assert_eq!(mem.region().read_frame(&mut last, &mut out), Read::Invalid);
        mem.poke_u32(AT_HEIGHT, h as u32);
        mem.poke_u32(AT_WIDTH, w as u32);
        mem.poke_u32(AT_STRIDE, 8);
        assert_eq!(mem.region().read_frame(&mut last, &mut out), Read::Invalid);
        mem.poke_u32(AT_STRIDE, 16);
        assert!(matches!(
            mem.region().read_frame(&mut last, &mut out),
            Read::Frame { .. }
        ));
        mem.poke_u32(AT_STATE, 77);
        assert_eq!(mem.region().read_frame(&mut last, &mut out), Read::Invalid);

        // A region too small for the window is not made.
        let mut mem = Memory::new(len - 1);
        assert!(mem.region().init(w, h).is_err());
        assert_eq!(region_len(0, 4), None);
        assert_eq!(region_len(MAX_SIDE as usize + 1, 4), None);
        assert_eq!(
            region_len(MAX_SIDE as usize, MAX_SIDE as usize),
            Some(HEADER_LEN + 4 * (MAX_SIDE as usize) * (MAX_SIDE as usize))
        );
    }
}
