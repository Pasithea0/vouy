//! Engine functions called in this process, instead of starting the binary
//! again or keeping a second copy of the logic in Rust. The Zig side is
//! `src/app_ffi.zig`. Every function there is pure: it keeps no state, starts
//! no threads, does no I/O, and hands back nothing to free. Agent turns stay
//! in the `acp` process, so an engine crash cannot close the window.

unsafe extern "C" {
    fn vouy_engine_version(len: *mut usize) -> *const u8;
    fn vouy_diff_counts(old: *const u8, old_len: usize, new: *const u8, new_len: usize, added: *mut usize, removed: *mut usize) -> bool;
}

/// The linked engine's version, such as `0.0.20`.
pub fn version() -> &'static str {
    let mut len = 0;
    // SAFETY: the engine returns static memory of `len` bytes.
    let bytes = unsafe { std::slice::from_raw_parts(vouy_engine_version(&mut len), len) };
    std::str::from_utf8(bytes).unwrap_or_default()
}

/// Lines added and removed between two texts, or `None` when memory runs out.
pub fn diff_counts(old: &str, new: &str) -> Option<(usize, usize)> {
    let (mut added, mut removed) = (0, 0);
    // SAFETY: both texts outlive the call, and the engine only reads them. An
    // empty `str` still has a pointer that is not null.
    let ok = unsafe { vouy_diff_counts(old.as_ptr(), old.len(), new.as_ptr(), new.len(), &mut added, &mut removed) };
    ok.then_some((added, removed))
}

#[cfg(test)]
mod tests {
    use super::{diff_counts, version};

    #[test]
    fn calls_the_linked_engine() {
        assert!(version().split('.').count() == 3, "{}", version());
        assert_eq!(diff_counts("", ""), Some((0, 0)));
        assert_eq!(diff_counts("a\nb\n", "a\nc\n"), Some((1, 1)));
        // A set comparison misses both of these.
        assert_eq!(diff_counts("}\n", "}\n}\n"), Some((1, 0)));
        assert_eq!(diff_counts("a\nb\nc\n", "b\nc\na\n"), Some((1, 1)));
    }
}
