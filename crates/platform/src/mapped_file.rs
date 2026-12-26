//! Large read-only data in an unnamed mapped file instead of the heap. The kernel loads the pages
//! that are read and can drop them again, so data that is mostly untouched costs little memory.
use std::io::Read;
use std::sync::Arc;

/// Temporary files that survive a reboot, so unlike `/tmp` not in memory (hier(7)).
const DIRECTORY: &str = "/var/tmp";

/// Copies exactly `len` bytes of `source` to a file without a name and maps it. `None` when the
/// source has another length or there is no room for it; the caller then keeps it on the heap.
pub fn store(source: &mut dyn Read, len: usize) -> Option<Arc<dyn AsRef<[u8]> + Send + Sync>> {
	let mut file = tempfile::tempfile_in(DIRECTORY).ok()?;
	// One byte more, to notice a longer source.
	let copied = std::io::copy(&mut source.take(len as u64 + 1), &mut file).ok()?;
	if copied != len as u64 || len == 0 {
		return None;
	}
	map(&file).map(|map| Arc::new(map) as _)
}

#[allow(unsafe_code)]
fn map(file: &std::fs::File) -> Option<memmap2::Mmap> {
	// SAFETY: the file has no name and its only descriptor closes after this, so nothing can
	// change or truncate it while it is mapped.
	unsafe { memmap2::Mmap::map(file) }.ok()
}

#[cfg(test)]
mod tests {
	#[test]
	fn stored_bytes_match_and_a_wrong_length_is_refused() {
		let source = (0..=u8::MAX).cycle().take(100_000).collect::<Vec<_>>();
		let store = |len| super::store(&mut source.as_slice(), len);
		assert_eq!((*store(source.len()).unwrap()).as_ref(), source);
		assert!(store(source.len() - 1).is_none());
		assert!(store(source.len() + 1).is_none());
	}
}
