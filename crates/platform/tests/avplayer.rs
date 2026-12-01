//! The macOS system player against synthetic fixtures. `AVPlayer` lives on the main thread
//! and is reached through the main queue, so this target has no test harness: the main
//! thread runs its run loop, as the app's event loop does, while the checks drive a player
//! from another thread.
#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn main() {
	let checks = std::thread::spawn(|| {
		macos::fixture_plays_seeks_and_ends_from_memory();
		macos::damaged_input_fails_within_the_declared_length();
	});
	while !checks.is_finished() {
		objc2_core_foundation::CFRunLoop::run_in_mode(
			// SAFETY: A constant of Core Foundation.
			unsafe { objc2_core_foundation::kCFRunLoopDefaultMode },
			0.02,
			false,
		);
	}
	if let Err(panic) = checks.join() {
		std::panic::resume_unwind(panic);
	}
	println!("avplayer: 2 checks passed");
}

#[cfg(target_os = "macos")]
mod macos {
	use platform::video::{
		INVALID, UNSUPPORTED,
		avplayer::{Player, SOURCE_FAILED, Status},
		probe::probe,
	};
	use std::{
		io::{Cursor, Read, Seek, SeekFrom},
		sync::{
			Arc,
			atomic::{AtomicBool, Ordering},
		},
		time::{Duration, Instant},
	};

	const FIXTURE: &[u8] = include_bytes!("../../../apps/desktop/tests/fixtures/video.mov");

	/// A stream that notes any read beyond the length the player was told or larger than
	/// the loader's chunk, and its own release.
	struct Tracked {
		bytes: Cursor<Vec<u8>>,
		len: u64,
		overran: Arc<AtomicBool>,
		released: Arc<AtomicBool>,
	}
	impl Read for Tracked {
		fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
			if self.bytes.position() + buffer.len() as u64 > self.len || buffer.len() > 256 * 1024 {
				self.overran.store(true, Ordering::Release);
			}
			self.bytes.read(buffer)
		}
	}
	impl Seek for Tracked {
		fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
			self.bytes.seek(position)
		}
	}
	impl Drop for Tracked {
		fn drop(&mut self) {
			self.released.store(true, Ordering::Release);
		}
	}

	/// Polls `ready` until it answers or ten seconds pass; playback runs in real time.
	fn wait<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
		let deadline = Instant::now() + Duration::from_secs(10);
		loop {
			if let Some(value) = ready() {
				return value;
			}
			assert!(Instant::now() < deadline, "timed out waiting for {what}");
			std::thread::sleep(Duration::from_millis(2));
		}
	}

	pub fn fixture_plays_seeks_and_ends_from_memory() {
		let never = AtomicBool::new(false);
		let header = probe(&mut Cursor::new(FIXTURE), FIXTURE.len() as u64).unwrap();
		let player = Player::open(
			Box::new(Cursor::new(FIXTURE)),
			FIXTURE.len() as u64,
			&header,
			&never,
		)
		.unwrap();
		assert_eq!(player.display_size(), (320, 180));
		assert!((2.9..3.1).contains(&player.duration()));
		player.set_volume(0.0);
		player.play();
		let (first, _, surface) = wait("the first picture", || player.frame(0.01).unwrap());
		assert!(first < 0.2, "{first}");
		assert_eq!(surface.display_size(), (320, 180));
		assert!(surface.to_picture().unwrap().is_valid());
		// A second, later picture: the player's own clock is running.
		let (later, _, _) = wait("playback", || player.frame(0.01).unwrap());
		assert!(later > first, "{later} after {first}");
		player.pause();
		player.seek(0.5, true);
		wait("the picture at the seek target", || {
			player
				.frame(0.0)
				.unwrap()
				.filter(|(pts, _, _)| (pts - 0.5).abs() < 0.03)
		});
		assert!((player.position().unwrap() - 0.5).abs() < 0.03);
		assert_eq!(player.status(), Status::Paused);
		// A paused seek to where the player already is brings no new picture; what a
		// caller can wait for is the seek finishing.
		player.seek(0.5, true);
		wait("a repeated seek to finish", || {
			(!player.seeking()).then_some(())
		});
		// A pause near the end is a pause, not the end: the session goes on from it.
		player.seek(player.duration() - 0.05, true);
		wait("the picture near the end", || player.frame(0.0).unwrap());
		assert_eq!(player.status(), Status::Paused);
		player.seek(player.duration() - 0.3, true);
		player.play();
		wait("the end", || {
			(player.status() == Status::Ended).then_some(())
		});
	}

	/// A header cut short, noise behind a movie header and a stream shorter than its declared
	/// length all fail instead of waiting; the player never reads past the length it was
	/// given and lets go of the stream when it is dropped.
	pub fn damaged_input_fails_within_the_declared_length() {
		let open = |bytes: Vec<u8>, len: u64| {
			let (overran, released) = (Arc::<AtomicBool>::default(), Arc::<AtomicBool>::default());
			let source = Tracked {
				bytes: Cursor::new(bytes),
				len,
				overran: overran.clone(),
				released: released.clone(),
			};
			// The header probe comes first, as it does in the app.
			let header = probe(&mut Cursor::new(&source.bytes.get_ref()[..]), len).unwrap();
			let result = Player::open(Box::new(source), len, &header, &AtomicBool::new(false));
			(result, overran, released)
		};
		let run = |player: Player| {
			player.set_volume(0.0);
			player.play();
			// In the player loop's order: its first error is the one the ui shows.
			wait("a failure or the end", || {
				let status = player.status();
				match (player.frame(0.01), status) {
					(Err(error), _) | (Ok(None), Status::Failed(error)) => Some(Err(error)),
					(Ok(_), Status::Ended) => Some(Ok(())),
					_ => None,
				}
			})
		};

		// The whole file is there, but the player is told it ends inside the movie header.
		let (result, overran, released) = open(FIXTURE.to_vec(), 2000);
		assert!(matches!(result.err(), Some(UNSUPPORTED | INVALID)));
		wait("the stream's release", || {
			released.load(Ordering::Acquire).then_some(())
		});
		assert!(!overran.load(Ordering::Acquire));

		// A header that promises a movie, followed by noise.
		let mut noise = FIXTURE[..32].to_vec();
		noise.extend((0..4096_u32).map(|index| (index.wrapping_mul(2_654_435_761) >> 24) as u8));
		let len = noise.len() as u64;
		let (result, overran, _) = open(noise, len);
		assert!(matches!(result.err(), Some(UNSUPPORTED | INVALID)));
		assert!(!overran.load(Ordering::Acquire));

		// The stream ends before the length it declared: a download failure, which another
		// decoder would not fix.
		let (result, _, released) =
			open(FIXTURE[..FIXTURE.len() / 2].to_vec(), FIXTURE.len() as u64);
		assert_eq!(result.map(run).unwrap_or_else(Err), Err(SOURCE_FAILED));
		wait("the stream's release", || {
			released.load(Ordering::Acquire).then_some(())
		});
	}
}
