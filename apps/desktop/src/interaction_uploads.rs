//! Native file selection scoped to the current application modal, separate from the composer.
use crate::{Desktop, uploads::Uploads};
use client_core::{Command, auth::AuthState};
use model::Id;
#[derive(Default)]
pub(crate) struct Files {
	scope: Option<(u64, Id, Id)>,
	fields: Vec<(String, Uploads)>,
	slash_fields: Vec<(String, Uploads)>,
}
impl Desktop {
	pub(crate) fn poll_slash_files(&mut self, ctx: &eframe::egui::Context) {
		if let Some(custom_id) = self.messaging.slash_file_removal.take() {
			self.remove_slash_file(&custom_id);
		}
		let allowed = self.state.auth == client_core::auth::AuthState::Authenticated
			&& self.state.gateway_connected;
		// Keep only the owning interaction alive while its upload runs; picker
		// and preview work must not extend unrelated pending interactions.
		if let Some(pending) = &mut self.state.interactions.pending {
			let owns = self
				.interaction_files
				.slash_fields
				.iter()
				.any(|(_, files)| {
					files.uploading_now() && files.upload_nonce() == Some(pending.nonce.as_str())
				});
			if owns {
				pending.deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
			}
		}
		// Selecting a channel resets the interaction, so an upload whose interaction is gone
		// would finish and send a command nobody tracks: cancel it, as leaving the channel did.
		let tracked = self
			.state
			.interactions
			.pending
			.as_ref()
			.map(|pending| pending.nonce.as_str());
		for (_, uploads) in &mut self.interaction_files.slash_fields {
			if uploads.uploading_now()
				&& uploads
					.upload_nonce()
					.is_some_and(|nonce| tracked != Some(nonce))
			{
				uploads.cancel_transfer();
			}
		}
		let mut offset = 0;
		for (custom_id, uploads) in &mut self.interaction_files.slash_fields {
			uploads.poll(self.state.generation, self.state.selected, allowed, ctx);
			// Each slash attachment option holds at most one file.
			while uploads.files().len() > 1 {
				uploads.remove_at(1);
			}
			let files = uploads.files();
			let count = files.len();
			self.messaging.set_slash_files(
				custom_id,
				files
					.into_iter()
					.enumerate()
					.map(|(i, (name, _))| (offset + i, name))
					.collect(),
			);
			offset += count;
			if let Some(error) = uploads.take_notice() {
				self.state.interactions.error = Some(error);
			}
		}
	}
	pub(crate) fn choose_slash_files(&mut self, ctx: &eframe::egui::Context) {
		let Some(custom_id) = self.messaging.slash_file_request.take() else {
			return;
		};
		if self.state.demo || self.fixture_only {
			return;
		}
		let Some(channel) = self.state.selected else {
			return;
		};
		if !self.state.can_view(channel) {
			return;
		}
		// Drop selections belonging to earlier command forms; only the active
		// form's key is still relevant (busy uploads keep their fields).
		let active_prefix = custom_id.split(':').next().unwrap_or_default();
		self.interaction_files
			.slash_fields
			.retain(|(id, uploads)| id.split(':').next() == Some(active_prefix) || uploads.busy());
		let index = if let Some(index) = self
			.interaction_files
			.slash_fields
			.iter()
			.position(|(id, _)| *id == custom_id)
		{
			index
		} else {
			if self.interaction_files.slash_fields.len() >= 10 {
				return;
			}
			self.interaction_files
				.slash_fields
				.push((custom_id.clone(), Uploads::default()));
			self.interaction_files.slash_fields.len() - 1
		};
		let uploads = &mut self.interaction_files.slash_fields[index].1;
		if uploads.busy() {
			return;
		}
		uploads.remove();
		self.messaging.set_slash_files(&custom_id, vec![]);
		if let Err(error) = uploads.start_choose_single(
			self.state.generation,
			channel,
			self.runtime.handle(),
			ctx,
			self.window.clone(),
		) {
			self.state.interactions.error = Some(error);
		}
	}
	pub(crate) fn remove_slash_file(&mut self, custom_id: &str) {
		if let Some((_, uploads)) = self
			.interaction_files
			.slash_fields
			.iter_mut()
			.find(|(id, _)| id == custom_id)
		{
			uploads.remove();
		}
		self.messaging.set_slash_files(custom_id, vec![]);
	}
	pub(crate) fn slash_upload(&mut self, command: Command) {
		let channel = self.state.selected;
		// The submitted form's key never reaches the wire request and the composer
		// resets before dispatch, so resolve ownership from the staged fields
		// themselves: fields stamped for this nonce (see `sends` below) or, before
		// stamping, the single form whose fields hold the referenced sources.
		// Refuse to guess across forms: without a live key we match only fields
		// that still belong to an upload already stamped with this nonce.
		let nonce = match &command {
			Command::Interaction(request) => request.nonce.clone(),
			_ => String::new(),
		};
		let command_key = self
			.messaging
			.take_slash_submitted_key()
			.or_else(|| self.messaging.slash_active_key())
			.or_else(|| {
				self.interaction_files
					.slash_fields
					.iter()
					.find(|(_, uploads)| uploads.upload_nonce() == Some(nonce.as_str()))
					.and_then(|(id, _)| id.split(':').next().and_then(|p| p.parse::<u64>().ok()))
			});
		let mut sources = vec![];
		if let Some(channel) = channel {
			for (custom_id, uploads) in &mut self.interaction_files.slash_fields {
				// Only fields staged for the submitting form contribute sources.
				if let Some(key) = command_key
					&& custom_id
						.split(':')
						.next()
						.and_then(|p| p.parse::<u64>().ok())
						!= Some(key)
				{
					continue;
				}
				while uploads.files().len() > 1 {
					uploads.remove_at(1);
				}
				if let Some(mut selected) = uploads.take_source(self.state.generation, channel) {
					sources.append(&mut selected);
				}
			}
			// Staged fields are released only after tracking starts (below);
			// releasing them here would orphan the upload tracker.
		}
		let allowed = !self.fixture_only
			&& !self.state.demo
			&& self.state.gateway_connected
			&& self.state.auth == client_core::auth::AuthState::Authenticated;
		if !allowed
			|| sources.is_empty()
			|| sources.len() > 10
			|| sources
				.iter()
				.map(discord_api::upload::Source::size)
				.sum::<u64>()
				> discord_api::upload::MAX_TOTAL_BYTES
			|| self.connection.is_none()
		{
			self.state.command_rejected(command);
			self.state.interactions.error =
				Some("Files were not sent; select up to 10 files totaling at most 1 GB");
			return;
		}
		let (progress, receive) =
			tokio::sync::watch::channel(discord_api::upload::Status::Preparing);
		let (cancel, _) = tokio::sync::watch::channel(false);
		let tracker = self
			.interaction_files
			.slash_fields
			.iter_mut()
			.find(|(id, uploads)| {
				command_key.is_none_or(|key| {
					id.split(':').next().and_then(|p| p.parse::<u64>().ok()) == Some(key)
				}) && !uploads.busy()
			});
		// The nonce goes to the tracker that took this upload. An earlier form's tracker may
		// still be finishing, and stamping that one would leave this upload uncancellable.
		let started = tracker.is_some_and(|(_, uploads)| {
			let started = uploads.begin_upload(receive, cancel.clone()).is_ok();
			if started {
				uploads.sends(&nonce);
			}
			started
		});
		if !started {
			self.state.command_rejected(command);
			return;
		}
		// Tracking owns the submitted form now; release its remaining staged fields.
		if let Some(key) = command_key {
			self.interaction_files.slash_fields.retain(|(id, uploads)| {
				!(id.split(':').next().and_then(|p| p.parse::<u64>().ok()) == Some(key)
					&& !uploads.uploading_now())
			});
		}
		let request = crate::uploads::UploadRequest {
			command,
			source: sources,
			progress,
			cancel,
		};
		if let Err(error) = self.connection.as_ref().unwrap().uploads.try_send(request) {
			self.state.command_rejected(error.into_inner().command);
		}
	}
	pub(crate) fn poll_interaction_files(&mut self, ctx: &eframe::egui::Context) {
		let scope = self.state.interactions.modal.as_ref().and_then(|modal| {
			self.state
				.selected
				.map(|channel| (self.state.generation, modal.id, channel))
		});
		if self.interaction_files.scope != scope {
			self.interaction_files = Files {
				scope,
				..Default::default()
			};
		}
		let allowed = self.state.auth == AuthState::Authenticated && self.state.gateway_connected;
		if self
			.interaction_files
			.fields
			.iter()
			.any(|(_, files)| files.busy())
			&& let Some(pending) = &mut self.state.interactions.pending
		{
			pending.deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
		}
		let mut offset = 0;
		for (custom_id, uploads) in &mut self.interaction_files.fields {
			uploads.poll(self.state.generation, self.state.selected, allowed, ctx);
			let files = uploads.files();
			let count = files.len();
			self.messaging.set_interaction_files(
				custom_id,
				files
					.into_iter()
					.enumerate()
					.map(|(i, (name, _))| (offset + i, name))
					.collect(),
			);
			offset += count;
			if let Some(error) = uploads.take_notice() {
				self.state.interactions.error = Some(error);
			}
		}
	}
	pub(crate) fn choose_interaction_files(&mut self, ctx: &eframe::egui::Context) {
		let Some(custom_id) = self.messaging.interaction_file_request.take() else {
			return;
		};
		if self.state.demo || self.fixture_only || self.state.interactions.busy() {
			return;
		}
		let Some((generation, modal, channel)) = self.interaction_files.scope else {
			return;
		};
		if generation != self.state.generation
			|| self
				.state
				.interactions
				.modal
				.as_ref()
				.is_none_or(|m| m.id != modal)
		{
			return;
		}
		if !self.state.can_view(channel) {
			return;
		}
		let index = if let Some(index) = self
			.interaction_files
			.fields
			.iter()
			.position(|(id, _)| *id == custom_id)
		{
			index
		} else {
			if self.interaction_files.fields.len() == 5 {
				return;
			}
			self.interaction_files
				.fields
				.push((custom_id.clone(), Uploads::default()));
			self.interaction_files.fields.len() - 1
		};
		let uploads = &mut self.interaction_files.fields[index].1;
		if uploads.busy() {
			return;
		}
		uploads.remove();
		self.messaging.set_interaction_files(&custom_id, vec![]);
		if let Err(error) = uploads.start_choose(
			generation,
			channel,
			self.runtime.handle(),
			ctx,
			self.window.clone(),
		) {
			self.state.interactions.error = Some(error);
		}
	}
	pub(crate) fn interaction_upload(&mut self, command: Command) {
		let channel = self.state.selected;
		let mut sources = vec![];
		if let Some(channel) = channel {
			for (_, uploads) in &mut self.interaction_files.fields {
				if let Some(mut selected) = uploads.take_source(self.state.generation, channel) {
					sources.append(&mut selected);
				}
			}
		}
		let allowed = !self.fixture_only
			&& !self.state.demo
			&& self.state.gateway_connected
			&& self.state.auth == AuthState::Authenticated;
		if !allowed
			|| sources.is_empty()
			|| sources.len() > 10
			|| sources
				.iter()
				.map(discord_api::upload::Source::size)
				.sum::<u64>()
				> discord_api::upload::MAX_TOTAL_BYTES
			|| self.connection.is_none()
		{
			self.state.command_rejected(command);
			self.state.interactions.error =
				Some("Files were not sent; select up to 10 files totaling at most 1 GB");
			return;
		}
		let (progress, receive) =
			tokio::sync::watch::channel(discord_api::upload::Status::Preparing);
		let (cancel, _) = tokio::sync::watch::channel(false);
		if self
			.interaction_files
			.fields
			.first_mut()
			.is_none_or(|(_, uploads)| uploads.begin_upload(receive, cancel.clone()).is_err())
		{
			self.state.command_rejected(command);
			return;
		}
		let request = crate::uploads::UploadRequest {
			command,
			source: sources,
			progress,
			cancel,
		};
		if let Err(error) = self.connection.as_ref().unwrap().uploads.try_send(request) {
			self.state.command_rejected(error.into_inner().command);
		}
	}
}
pub(crate) fn has_files(components: &[model::Component]) -> bool {
	components.iter().any(|c| {
		c.kind == 19 && !c.values.is_empty()
			|| has_files(&c.components)
			|| c.component
				.as_deref()
				.is_some_and(|c| has_files(std::slice::from_ref(c)))
	})
}
