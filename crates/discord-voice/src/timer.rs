//! Media threads with a precise OS timer; see [`platform::media_timer`].
use std::future::Future;

pub(crate) use platform::media_timer::Resolution;

/// Run one media loop on its own thread and single-threaded runtime, so gateway, image and
/// UI tasks on the shared application runtime cannot delay audio ticks or paced video.
/// Dropping the returned future (a task abort) stops the loop at its next await.
pub(crate) async fn isolated<F, Fut>(name: &'static str, start: F) -> Result<(), &'static str>
where
	F: FnOnce() -> Fut + Send + 'static,
	Fut: Future<Output = Result<(), &'static str>>,
{
	let (mut done, result) = tokio::sync::oneshot::channel();
	std::thread::Builder::new()
		.name(name.into())
		.spawn(move || {
			let _resolution = Resolution::acquire();
			let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
				.enable_all()
				.build()
			else {
				let _ = done.send(Err("Media runtime could not start"));
				return;
			};
			let outcome = runtime.block_on(async {
				let work = start();
				tokio::pin!(work);
				tokio::select! {
					outcome = &mut work => Some(outcome),
					() = done.closed() => None,
				}
			});
			if let Some(outcome) = outcome {
				let _ = done.send(outcome);
			}
		})
		.map_err(|_| "Media thread could not start")?;
	result
		.await
		.unwrap_or(Err("Media thread stopped unexpectedly"))
}
