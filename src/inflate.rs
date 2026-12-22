//! Raw deflate, unpacked by the chip's ROM (miniz `tinfl`): no code of our own in the firmware.

use core::ffi::c_void;

extern "C" {
    /// miniz: `r` = tinfl_decompressor; returns 0 when done, > 0 = wants more, < 0 = bad data.
    fn tinfl_decompress(r: *mut c_void, src: *const u8, src_len: *mut usize, out0: *mut u8, out: *mut u8, out_len: *mut usize, flags: u32) -> i32;
}

/// sizeof(tinfl_decompressor) is just under 11 KB: on the heap, no stack here has room for it.
const STATE: usize = 12 * 1024;
/// The whole output is there: matches are copied from it, no window needed.
const NON_WRAPPING: u32 = 4;

/// Unpack `src` into `dst`, which must be exactly as long as the unpacked data.
pub fn inflate(src: &[u8], dst: &mut [u8]) -> bool {
    // zeroed = tinfl_init(); u64 for the alignment
    let mut state = vec![0u64; STATE / 8];
    let (mut n, mut m) = (src.len(), dst.len());
    // SAFETY: both lengths belong to live slices; tinfl never writes past out + out_len
    let r = unsafe { tinfl_decompress(state.as_mut_ptr().cast(), src.as_ptr(), &mut n, dst.as_mut_ptr(), dst.as_mut_ptr(), &mut m, NON_WRAPPING) };
    r == 0 && m == dst.len()
}
