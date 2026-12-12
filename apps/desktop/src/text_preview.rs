//! Explicit, in-memory fetch of one small text attachment for the preview dialog.
//! One request at a time, bounded by bytes and time; nothing is written to disk or logged.
use model::{Attachment, Id};
use std::{
	sync::{
		Arc, Mutex,
		atomic::{AtomicBool, Ordering},
	},
	time::Duration,
};

type Slot = Arc<Mutex<Option<(Id, Result<String, String>)>>>;

#[derive(Default)]
pub struct TextPreviews {
	slot: Slot,
	active: Option<(Id, Arc<AtomicBool>)>,
}

impl TextPreviews {
	pub fn start(
		&mut self,
		attachment: Attachment,
		runtime: &tokio::runtime::Handle,
		context: &eframe::egui::Context,
	) -> Result<(), &'static str> {
		self.cancel();
		if attachment.size > ui::TEXT_PREVIEW_MAX_BYTES {
			return Err("Preview supports files up to 512 KiB");
		}
		let url = crate::downloads::original_url(&attachment).ok_or("Preview unavailable")?;
		let cancelled = Arc::new(AtomicBool::new(false));
		self.active = Some((attachment.id, cancelled.clone()));
		let slot = self.slot.clone();
		let context = context.clone();
		let id = attachment.id;
		let expected = attachment.size;
		runtime.spawn(async move {
			let result = fetch(url, expected, &cancelled).await;
			if cancelled.load(Ordering::Acquire) {
				return;
			}
			*slot.lock().expect("text preview slot") = Some((id, result.map_err(str::to_owned)));
			context.request_repaint();
		});
		Ok(())
	}

	/// Abandon the active request when its dialog closes; a late result is dropped.
	pub fn cancel(&mut self) {
		if let Some((_, cancelled)) = self.active.take() {
			cancelled.store(true, Ordering::Release);
		}
	}

	pub fn active(&self) -> Option<Id> {
		self.active.as_ref().map(|(id, _)| *id)
	}

	pub fn poll(&mut self) -> Option<(Id, Result<String, String>)> {
		let result = self.slot.lock().expect("text preview slot").take()?;
		if self.active() == Some(result.0) {
			self.active = None;
			Some(result)
		} else {
			None
		}
	}
}

async fn fetch(
	url: url::Url,
	expected: u64,
	cancelled: &AtomicBool,
) -> Result<String, &'static str> {
	let client = client_core::fingerprint::client_builder()
		.redirect(wreq::redirect::Policy::none())
		.connect_timeout(Duration::from_secs(15))
		.read_timeout(Duration::from_secs(20))
		.timeout(Duration::from_secs(60))
		.build()
		.map_err(|_| "Preview unavailable")?;
	let response =
		client_core::fingerprint::discord_request(client.get(url.as_str()), url.as_str())
			.header(wreq::header::ACCEPT_ENCODING, "identity")
			.send()
			.await
			.map_err(|_| "Preview download failed")?;
	if response.status() != wreq::StatusCode::OK {
		return Err("Attachment unavailable; reload the conversation and try again");
	}
	if response
		.headers()
		.get(wreq::header::CONTENT_ENCODING)
		.is_some_and(|encoding| encoding != "identity")
	{
		return Err("Unexpected attachment encoding");
	}
	let limit = expected.min(ui::TEXT_PREVIEW_MAX_BYTES) as usize;
	let mut body = Vec::with_capacity(limit);
	let mut stream = std::pin::pin!(response.bytes_stream());
	while let Some(chunk) = futures_util::StreamExt::next(&mut stream).await {
		if cancelled.load(Ordering::Acquire) {
			return Err("Cancelled");
		}
		let chunk = chunk.map_err(|_| "Preview transfer interrupted")?;
		if body.len() + chunk.len() > limit {
			return Err("Attachment is larger than its reported size");
		}
		body.extend_from_slice(&chunk);
	}
	decode(body)
}

/// Text attachments are UTF-8 in practice; binary content is refused rather than shown.
fn decode(body: Vec<u8>) -> Result<String, &'static str> {
	if body.contains(&0) {
		return Err("This file is not text");
	}
	Ok(match String::from_utf8(body) {
		Ok(text) => text,
		Err(error) => String::from_utf8_lossy(error.as_bytes()).into_owned(),
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn decode_refuses_binary_and_keeps_arabic_utf8() {
		assert_eq!(decode("# عنوان\n".into()).unwrap(), "# عنوان\n");
		assert!(decode(vec![b'a', 0, b'b']).is_err());
		assert_eq!(decode(vec![b'a', 0xff]).unwrap(), "a\u{fffd}");
	}
}
