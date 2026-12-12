//! Bounded pagination for the GitHub release list.

const RELEASE_LIMIT: usize = 100;
const PAGE_BYTES: usize = 2 * 1024 * 1024;
/// A single unusually large release can also be returned by Production's /latest.
pub(super) const SINGLE_RELEASE_BYTES: usize = 8 * 1024 * 1024;
const TOTAL_BYTES: usize = 16 * 1024 * 1024;

pub(super) struct Pages {
	per_page: usize,
	page: usize,
	items: usize,
	bytes: usize,
}

impl Pages {
	pub(super) fn new() -> Self {
		Self {
			per_page: 20,
			page: 1,
			items: 0,
			bytes: 0,
		}
	}

	pub(super) fn request(&self) -> (usize, usize, usize) {
		(
			self.per_page,
			self.page,
			if self.per_page == 1 {
				SINGLE_RELEASE_BYTES
			} else {
				PAGE_BYTES
			},
		)
	}

	/// Retry from the beginning: changing per_page without restarting skips or repeats releases.
	pub(super) fn retry_smaller(&mut self) -> bool {
		self.per_page = match self.per_page {
			20 => 10,
			10 => 5,
			5 => 1,
			_ => return false,
		};
		self.page = 1;
		self.items = 0;
		self.bytes = 0;
		true
	}

	/// Validate each page and total memory budget. Returns true after the final page.
	pub(super) fn accept(&mut self, count: usize, bytes: usize) -> Result<bool, &'static str> {
		if count > self.per_page || self.items.saturating_add(count) > RELEASE_LIMIT {
			return Err("The release list exceeds its limit.");
		}
		self.bytes = self
			.bytes
			.checked_add(bytes)
			.ok_or("Release metadata exceeds the size limit.")?;
		if self.bytes > TOTAL_BYTES {
			return Err("Release metadata exceeds the size limit.");
		}
		self.items += count;
		self.page += 1;
		Ok(count < self.per_page || self.items == RELEASE_LIMIT)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reads_up_to_one_hundred_releases_and_stops_on_short_page() {
		let mut pages = Pages::new();
		for page in 1..=5 {
			assert_eq!(pages.request(), (20, page, PAGE_BYTES));
			assert_eq!(pages.accept(20, 600_000), Ok(page == 5));
		}
		let mut short = Pages::new();
		assert_eq!(short.accept(20, 20), Ok(false));
		assert_eq!(short.accept(4, 4), Ok(true));
	}

	#[test]
	fn oversize_page_restarts_without_skipping_releases() {
		let mut pages = Pages::new();
		assert_eq!(pages.accept(20, 100), Ok(false));
		for size in [10, 5, 1] {
			assert!(pages.retry_smaller());
			assert_eq!(
				pages.request(),
				(
					size,
					1,
					if size == 1 {
						SINGLE_RELEASE_BYTES
					} else {
						PAGE_BYTES
					}
				)
			);
		}
		assert!(!pages.retry_smaller());
	}

	#[test]
	fn rejects_excess_items_and_aggregate_bytes() {
		let mut pages = Pages::new();
		assert!(pages.accept(21, 0).is_err());
		let mut pages = Pages::new();
		assert!(pages.accept(20, TOTAL_BYTES + 1).is_err());
	}
}
