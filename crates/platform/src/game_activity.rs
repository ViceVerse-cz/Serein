//! Opt-in private local IPC transport: the Discord-compatible game-activity slots and the
//! local API's fixed endpoint. No Discord connection; process detection for games without
//! RPC lives in `platform::processes`.
//! The caller owns framing, timeouts, client limits and what it publishes.

#[cfg(any(windows, unix))]
pub use native::{Listener, Stream, private_endpoint};

#[cfg(windows)]
mod native {
	use std::{
		io,
		pin::Pin,
		task::{Context, Poll},
	};
	use tokio::{
		io::{AsyncRead, AsyncWrite, ReadBuf},
		net::windows::named_pipe::{NamedPipeServer, ServerOptions},
	};

	pub struct Stream(NamedPipeServer);

	impl Drop for Stream {
		fn drop(&mut self) {
			// Mio otherwise preserves pending writes on drop, allowing a non-reading
			// client to retain the pipe after sharing is disabled or the session ends.
			let _ = self.0.disconnect();
		}
	}

	impl AsyncRead for Stream {
		fn poll_read(
			mut self: Pin<&mut Self>,
			cx: &mut Context<'_>,
			buf: &mut ReadBuf<'_>,
		) -> Poll<io::Result<()>> {
			Pin::new(&mut self.0).poll_read(cx, buf)
		}
	}

	impl AsyncWrite for Stream {
		fn poll_write(
			mut self: Pin<&mut Self>,
			cx: &mut Context<'_>,
			buf: &[u8],
		) -> Poll<io::Result<usize>> {
			Pin::new(&mut self.0).poll_write(cx, buf)
		}
		fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
			Pin::new(&mut self.0).poll_flush(cx)
		}
		fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
			Pin::new(&mut self.0).poll_shutdown(cx)
		}
	}

	pub struct Listener {
		server: Stream,
		name: String,
		dacl: Vec<u16>,
	}

	impl Listener {
		/// Bind the first free standard slot without joining another server's pipe.
		/// Requires an entered Tokio runtime with I/O enabled (including spawn_blocking).
		pub fn bind() -> io::Result<Self> {
			let mut last = None;
			for index in 0..10 {
				match Self::bind_named(&format!(r"\\.\pipe\discord-ipc-{index}")) {
					Ok(listener) => return Ok(listener),
					Err(error) => last = Some(error),
				}
			}
			Err(last.expect("ten slots were attempted"))
		}

		/// Bind the one endpoint [`private_endpoint`] names. It fails while another server
		/// owns that name, so a caller never joins or replaces someone else's pipe.
		pub fn bind_private(name: &str) -> io::Result<Self> {
			Self::bind_named(&private_endpoint(name)?)
		}

		fn bind_named(name: &str) -> io::Result<Self> {
			let dacl = current_user_dacl()?;
			let server = create_pipe(name, &dacl, true)?;
			Ok(Self {
				server,
				name: name.into(),
				dacl,
			})
		}

		/// The pipe name clients open.
		pub fn address(&self) -> String {
			self.name.clone()
		}

		pub async fn accept(&mut self) -> io::Result<Stream> {
			self.server.0.connect().await?;
			// Keep this owned instance alive while reserving the next one: no name-hijack gap.
			let next = match create_pipe(&self.name, &self.dacl, false) {
				Ok(next) => next,
				Err(error) => {
					// This instance already has a peer and could not take another until it is
					// disconnected, so a later accept would fail for good.
					let _ = self.server.0.disconnect();
					return Err(error);
				}
			};
			Ok(std::mem::replace(&mut self.server, next))
		}
	}

	/// The address a local client opens for `name`: a pipe only this Windows user can open.
	pub fn private_endpoint(name: &str) -> io::Result<String> {
		Ok(format!(r"\\.\pipe\{name}"))
	}

	#[allow(unsafe_code)]
	fn current_user_dacl() -> io::Result<Vec<u16>> {
		use windows::{
			Win32::{
				Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree},
				Security::{
					Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_QUERY,
					TOKEN_USER, TokenUser,
				},
				System::Threading::{GetCurrentProcess, OpenProcessToken},
			},
			core::PWSTR,
		};
		let mut token = HANDLE::default();
		// SAFETY: output is a valid handle slot; only the current process token is queried.
		unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }
			.map_err(io::Error::other)?;
		// TOKEN_USER plus the maximum-size SID fit in this bounded, pointer-aligned buffer.
		let mut storage = [0usize; 128];
		let mut length = 0;
		// SAFETY: buffer is writable and aligned for TOKEN_USER, with its actual byte size.
		let result = unsafe {
			GetTokenInformation(
				token,
				TokenUser,
				Some(storage.as_mut_ptr().cast()),
				std::mem::size_of_val(&storage) as u32,
				&mut length,
			)
		};
		// SAFETY: this function owns the successful OpenProcessToken result.
		let _ = unsafe { CloseHandle(token) };
		result.map_err(io::Error::other)?;
		// SAFETY: successful GetTokenInformation initialized TOKEN_USER and its in-buffer SID.
		let user = unsafe { &*storage.as_ptr().cast::<TOKEN_USER>() };
		let mut sid = PWSTR::null();
		// SAFETY: SID remains backed by storage; Windows allocates the output string.
		unsafe { ConvertSidToStringSidW(user.User.Sid, &mut sid) }.map_err(io::Error::other)?;
		// SAFETY: successful conversion returned a NUL-terminated UTF-16 string.
		let text = unsafe { sid.to_string() };
		// SAFETY: ConvertSidToStringSidW requires LocalFree for its allocation.
		unsafe { LocalFree(Some(HLOCAL(sid.0.cast()))) };
		let text = text.map_err(io::Error::other)?;
		Ok(format!("D:P(A;;GA;;;{text})")
			.encode_utf16()
			.chain([0])
			.collect())
	}

	#[allow(unsafe_code)]
	fn create_pipe(name: &str, dacl: &[u16], first: bool) -> io::Result<Stream> {
		use windows::{
			Win32::{
				Foundation::{HLOCAL, LocalFree},
				Security::{
					Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW,
					PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
				},
			},
			core::PCWSTR,
		};
		let mut descriptor = PSECURITY_DESCRIPTOR::default();
		// SAFETY: dacl is the owned NUL-terminated SDDL constructed above; output is writable.
		unsafe {
			ConvertStringSecurityDescriptorToSecurityDescriptorW(
				PCWSTR(dacl.as_ptr()),
				1,
				&mut descriptor,
				None,
			)
		}
		.map_err(io::Error::other)?;
		let mut attributes = SECURITY_ATTRIBUTES {
			nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
			lpSecurityDescriptor: descriptor.0,
			bInheritHandle: false.into(),
		};
		// SAFETY: attributes and its descriptor remain valid for synchronous pipe creation.
		let result = unsafe {
			ServerOptions::new()
				.first_pipe_instance(first)
				.reject_remote_clients(true)
				.max_instances(9) // Eight active clients plus the next reserved listener.
				.in_buffer_size(16 * 1024)
				.out_buffer_size(16 * 1024)
				.create_with_security_attributes_raw(
					name,
					(&mut attributes as *mut SECURITY_ATTRIBUTES).cast(),
				)
		};
		// SAFETY: descriptor was allocated by the conversion function and is no longer needed.
		unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
		result.map(Stream)
	}

	#[cfg(test)]
	mod tests {
		use super::*;
		use tokio::{
			io::{AsyncReadExt, AsyncWriteExt},
			net::windows::named_pipe::ClientOptions,
		};

		#[tokio::test]
		async fn private_pipe_roundtrip_contention_and_release() {
			let name = format!(
				r"\\.\pipe\serein-test-{}-{}",
				std::process::id(),
				getrandom::u64().unwrap()
			);
			let mut listener = Listener::bind_named(&name).unwrap();
			assert!(Listener::bind_named(&name).is_err());
			for _ in 0..2 {
				let mut client = ClientOptions::new().open(&name).unwrap();
				let mut server =
					tokio::time::timeout(std::time::Duration::from_secs(2), listener.accept())
						.await
						.unwrap()
						.unwrap();
				client.write_all(b"synthetic").await.unwrap();
				let mut bytes = [0; 9];
				tokio::time::timeout(
					std::time::Duration::from_secs(2),
					server.read_exact(&mut bytes),
				)
				.await
				.unwrap()
				.unwrap();
				assert_eq!(&bytes, b"synthetic");
				server.write_all(b"reply").await.unwrap();
				let mut reply = [0; 5];
				tokio::time::timeout(
					std::time::Duration::from_secs(2),
					client.read_exact(&mut reply),
				)
				.await
				.unwrap()
				.unwrap();
				assert_eq!(&reply, b"reply");
				drop(server);
				drop(client);
				assert!(Listener::bind_named(&name).is_err());
			}
			// Keep a client alive without reading until its server-side output stalls.
			let idle_client = ClientOptions::new().open(&name).unwrap();
			let mut blocked = listener.accept().await.unwrap();
			assert!(
				tokio::time::timeout(std::time::Duration::from_millis(50), async {
					for _ in 0..8 {
						blocked.write_all(&[0; 16 * 1024]).await.unwrap();
					}
				})
				.await
				.is_err()
			);
			drop(blocked);
			drop(listener);
			// Mio cancels overlapped reads on drop; their IOCP completions release the
			// final handle references when the runtime next polls its I/O driver.
			tokio::time::timeout(std::time::Duration::from_secs(2), async {
				loop {
					match Listener::bind_named(&name) {
						Ok(rebound) => break rebound,
						Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
							tokio::time::sleep(std::time::Duration::from_millis(1)).await;
						}
						Err(error) => panic!("rebind failed: {error}"),
					}
				}
			})
			.await
			.expect("all owned pipe handles must release after I/O cancellation completes");
			drop(idle_client);
		}
	}
}

#[cfg(unix)]
mod native {
	use std::{
		fs, io,
		os::unix::{
			fs::{FileTypeExt, MetadataExt, PermissionsExt},
			net::UnixDatagram,
		},
		path::{Path, PathBuf},
	};
	use tokio::net::UnixListener;

	pub type Stream = tokio::net::UnixStream;

	pub struct Listener {
		listener: UnixListener,
		path: PathBuf,
		device: u64,
		inode: u64,
		uid: u32,
	}

	impl Listener {
		/// Bind the first free standard slot in the SDK's selected runtime/temp directory.
		/// Live sockets are never replaced; only this user's unanswered leftovers are removed.
		pub fn bind() -> io::Result<Self> {
			let directory = runtime_directory()?;
			let mut last = None;
			for index in 0..10 {
				match Self::bind_named(&directory.join(format!("discord-ipc-{index}"))) {
					Ok(listener) => return Ok(listener),
					Err(error) => last = Some(error),
				}
			}
			Err(last.expect("ten slots were attempted"))
		}

		/// Bind the one endpoint [`private_endpoint`] names. A live socket is never replaced;
		/// only this user's unanswered leftover is removed.
		pub fn bind_private(name: &str) -> io::Result<Self> {
			Self::bind_named(Path::new(&private_endpoint(name)?))
		}

		fn bind_named(path: &Path) -> io::Result<Self> {
			let uid = effective_uid();
			let directory = path
				.parent()
				.ok_or_else(|| io::Error::other("IPC directory is missing"))?;
			for ancestor in directory.ancestors() {
				let metadata = fs::symlink_metadata(ancestor)?;
				let trusted_owner = metadata.uid() == uid || metadata.uid() == 0;
				let private = metadata.mode() & 0o022 == 0;
				let shared_temp = metadata.uid() == 0 && metadata.mode() & 0o1000 != 0;
				if !metadata.is_dir() || !trusted_owner || !(private || shared_temp) {
					return Err(io::Error::new(
						io::ErrorKind::PermissionDenied,
						"IPC directory permissions are unsafe",
					));
				}
			}
			let listener = match UnixListener::bind(path) {
				Err(error)
					if error.kind() == io::ErrorKind::AddrInUse && remove_stale(path, uid) =>
				{
					UnixListener::bind(path)?
				}
				result => result?,
			};
			let metadata = fs::symlink_metadata(path)?;
			let owned = Self {
				listener,
				path: path.into(),
				device: metadata.dev(),
				inode: metadata.ino(),
				uid,
			};
			// The socket is not accepted before chmod; peer credentials also gate every client.
			fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
			Ok(owned)
		}

		/// The socket path clients open.
		pub fn address(&self) -> String {
			self.path.to_string_lossy().into_owned()
		}

		pub async fn accept(&mut self) -> io::Result<Stream> {
			loop {
				let (stream, _) = self.listener.accept().await?;
				// Other users and already-closed peers (such as another client's stale-slot
				// probe) are dropped without ending the listener.
				if stream
					.peer_cred()
					.is_ok_and(|credentials| credentials.uid() == self.uid)
				{
					return Ok(stream);
				}
			}
		}
	}

	impl Drop for Listener {
		fn drop(&mut self) {
			if let Ok(metadata) = fs::symlink_metadata(&self.path)
				&& metadata.file_type().is_socket()
				&& metadata.dev() == self.device
				&& metadata.ino() == self.inode
			{
				let _ = fs::remove_file(&self.path);
			}
		}
	}

	/// The runtime (or temporary) directory local clients look in, resolved through links.
	fn runtime_directory() -> io::Result<PathBuf> {
		let directory = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
			.into_iter()
			.find_map(std::env::var_os)
			.map(PathBuf::from)
			.unwrap_or_else(|| PathBuf::from("/tmp"));
		fs::canonicalize(directory)
	}

	/// The address a local client opens for `name`: a socket only this user can connect to.
	pub fn private_endpoint(name: &str) -> io::Result<String> {
		let path = runtime_directory()?.join(format!("{name}.sock"));
		path.into_os_string()
			.into_string()
			.map_err(|_| io::Error::other("IPC directory is not UTF-8"))
	}

	/// Remove this user's socket left by a killed or crashed client, as arRPC does. Flatpak keeps
	/// its private runtime directory across app restarts, so leftovers otherwise fill every slot.
	fn remove_stale(path: &Path, uid: u32) -> bool {
		let Ok(metadata) = fs::symlink_metadata(path) else {
			return false;
		};
		metadata.file_type().is_socket()
			&& metadata.uid() == uid
			// Stream probes enter a live listener's accept queue; datagrams do not.
			&& UnixDatagram::unbound()
				.and_then(|probe| probe.connect(path))
				.is_err_and(|error| error.kind() == io::ErrorKind::ConnectionRefused)
			&& fs::remove_file(path).is_ok()
	}

	#[allow(unsafe_code)]
	fn effective_uid() -> u32 {
		unsafe extern "C" {
			fn geteuid() -> u32;
		}
		// SAFETY: POSIX geteuid takes no arguments and always returns the effective user ID.
		unsafe { geteuid() }
	}

	#[cfg(test)]
	mod tests {
		use super::*;
		use tokio::io::{AsyncReadExt, AsyncWriteExt};

		#[tokio::test]
		async fn private_socket_roundtrip_contention_and_owned_cleanup() {
			// Sibling tests spawn shell processes. Keep socket ownership in an exact-test child
			// so a concurrent spawn cannot temporarily inherit the fixture's open descriptors.
			const CHILD: &str = "SEREIN_TEST_PRIVATE_SOCKET_CHILD";
			if std::env::var_os(CHILD).is_none() {
				let mut child = std::process::Command::new(std::env::current_exe().unwrap())
					.args([
						"--exact",
						"game_activity::native::tests::private_socket_roundtrip_contention_and_owned_cleanup",
						"--nocapture",
					])
					.env(CHILD, "1")
					.spawn()
					.unwrap();
				let result = tokio::time::timeout(std::time::Duration::from_secs(5), async {
					loop {
						if let Some(status) = child.try_wait()? {
							break Ok::<_, io::Error>(status);
						}
						tokio::time::sleep(std::time::Duration::from_millis(10)).await;
					}
				})
				.await;
				if !matches!(result, Ok(Ok(_))) {
					let _ = child.kill();
					let _ = child.wait();
				}
				assert!(
					result
						.expect("socket child must terminate within five seconds")
						.expect("socket child status must be readable")
						.success()
				);
				return;
			}
			let directory = fs::canonicalize(std::env::temp_dir()).unwrap();
			let path = directory.join(format!(
				"serein-test-{}-{}",
				std::process::id(),
				getrandom::u64().unwrap()
			));
			let mut listener = Listener::bind_named(&path).unwrap();
			assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
			assert!(Listener::bind_named(&path).is_err());
			let mut client = Stream::connect(&path).await.unwrap();
			let mut server = listener.accept().await.unwrap();
			client.write_all(b"synthetic").await.unwrap();
			let mut bytes = [0; 9];
			server.read_exact(&mut bytes).await.unwrap();
			assert_eq!(&bytes, b"synthetic");
			server.write_all(b"reply").await.unwrap();
			let mut reply = [0; 5];
			client.read_exact(&mut reply).await.unwrap();
			assert_eq!(&reply, b"reply");
			drop(server);
			drop(client);
			drop(listener);
			assert!(!path.exists());
			let listener = Listener::bind_named(&path).unwrap();
			fs::remove_file(&path).unwrap();
			fs::write(&path, b"replacement").unwrap();
			drop(listener);
			assert_eq!(fs::read(&path).unwrap(), b"replacement");
			fs::remove_file(&path).unwrap();
			drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
			assert!(path.exists(), "an unclean exit leaves the socket behind");
			drop(Listener::bind_named(&path).unwrap());
			assert!(!path.exists());
		}
	}
}
