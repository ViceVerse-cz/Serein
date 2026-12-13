//! Bounded, device-local KingMaps account slots and their isolated child processes.
//!
//! Slots contain routing and display metadata only. Authentication stays in each child's normal
//! credential store; this module never reads, writes, or forwards an account token.
use model::NetworkBypass;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub const MAX_ACCOUNTS: usize = 16;
pub const MAX_LABEL_CHARS: usize = 80;
pub const MAX_ACCOUNT_ID_LEN: usize = 64;
const SLOT_ID_LEN: usize = 32;
const MAX_CONFIG_BYTES: u64 = 256 * 1024;
const CONFIG_VERSION: u32 = 1;
pub const NETWORK_BYPASS_ENV: &str = "SEREIN_ACCOUNT_NETWORK";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountSlot {
	id: String,
	#[serde(default)]
	account_id: Option<String>,
	#[serde(default)]
	label: Option<String>,
	#[serde(default)]
	network_bypass: NetworkBypass,
}

impl AccountSlot {
	pub fn id(&self) -> &str {
		&self.id
	}
	pub fn account_id(&self) -> Option<&str> {
		self.account_id.as_deref()
	}
	pub fn label(&self) -> Option<&str> {
		self.label.as_deref()
	}
	pub fn network_bypass(&self) -> &NetworkBypass {
		&self.network_bypass
	}
}

/// A new slot has no `slot_id`; an update carries the opaque ID returned by `upsert`.
#[derive(Clone, Debug, Default)]
pub struct AccountDraft {
	pub slot_id: Option<String>,
	pub account_id: Option<String>,
	pub label: Option<String>,
	pub network_bypass: NetworkBypass,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountStatus {
	Stopped,
	Running { pid: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccountStatusEntry<'a> {
	pub slot_id: &'a str,
	pub status: AccountStatus,
}

#[derive(Debug)]
pub enum AccountError {
	StorageUnavailable(String),
	InvalidConfig(&'static str),
	InvalidAccountId,
	InvalidLabel,
	InvalidNetwork(&'static str),
	TooManyAccounts,
	NotFound,
	AlreadyRunning,
	NotRunning,
	#[cfg(not(any(target_os = "windows", target_os = "linux")))]
	ShowUnsupported,
	RandomUnavailable,
	LaunchFailed(String),
	StopFailed(String),
}

impl fmt::Display for AccountError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::StorageUnavailable(message) => {
				write!(f, "account storage unavailable: {message}")
			}
			Self::InvalidConfig(reason) => write!(f, "invalid account configuration: {reason}"),
			Self::InvalidAccountId => f.write_str("invalid account/user ID"),
			Self::InvalidLabel => f.write_str("invalid account label"),
			Self::InvalidNetwork(reason) => write!(f, "invalid account routing: {reason}"),
			Self::TooManyAccounts => {
				write!(f, "at most {MAX_ACCOUNTS} account slots are supported")
			}
			Self::NotFound => f.write_str("account slot not found"),
			Self::AlreadyRunning => f.write_str("account slot is already running"),
			Self::NotRunning => f.write_str("account slot is not running"),
			#[cfg(not(any(target_os = "windows", target_os = "linux")))]
			Self::ShowUnsupported => f.write_str("account window forwarding is unsupported here"),
			Self::RandomUnavailable => f.write_str("secure random ID generation unavailable"),
			Self::LaunchFailed(message) => write!(f, "account launch failed: {message}"),
			Self::StopFailed(message) => write!(f, "account stop failed: {message}"),
		}
	}
}

impl std::error::Error for AccountError {}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredConfig {
	version: u32,
	accounts: BoundedAccounts,
}

#[derive(Serialize)]
#[serde(transparent)]
struct BoundedAccounts(Vec<AccountSlot>);

impl<'de> Deserialize<'de> for BoundedAccounts {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		struct Visitor;
		impl<'de> serde::de::Visitor<'de> for Visitor {
			type Value = BoundedAccounts;
			fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
				write!(f, "at most {MAX_ACCOUNTS} account slots")
			}
			fn visit_seq<A: serde::de::SeqAccess<'de>>(
				self,
				mut sequence: A,
			) -> Result<Self::Value, A::Error> {
				let mut accounts = Vec::new();
				while let Some(account) = sequence.next_element()? {
					if accounts.len() == MAX_ACCOUNTS {
						return Err(serde::de::Error::custom("too many account slots"));
					}
					accounts.push(account);
				}
				Ok(BoundedAccounts(accounts))
			}
		}
		deserializer.deserialize_seq(Visitor)
	}
}

/// Owns local slot metadata and handles for children started by this supervisor instance.
/// Dropping the manager leaves children running; `stop` explicitly terminates and reaps one.
pub struct AccountManager {
	root: PathBuf,
	accounts: Vec<AccountSlot>,
	children: BTreeMap<String, Child>,
}

impl AccountManager {
	/// Loads from an explicit local root. Missing configuration starts an empty supervisor.
	pub fn load_from(root: PathBuf) -> Result<Self, AccountError> {
		let path = config_path(&root);
		let accounts = read_config(&path)?.unwrap_or_default();
		Ok(Self {
			root,
			accounts,
			children: BTreeMap::new(),
		})
	}

	pub fn list(&self) -> &[AccountSlot] {
		&self.accounts
	}

	/// Creates or updates a slot, returning its stable generated ID. Routing changes apply to the
	/// next launch, not an already running child. The in-memory list is unchanged if serialization
	/// or the atomic replacement fails.
	pub fn upsert(&mut self, draft: AccountDraft) -> Result<String, AccountError> {
		self.reap();
		validate_account_id(draft.account_id.as_deref())?;
		validate_label(draft.label.as_deref())?;
		let network_bypass = draft.network_bypass.scrubbed();
		network_bypass
			.validate()
			.map_err(AccountError::InvalidNetwork)?;

		let mut next = self.accounts.clone();
		let id = match draft.slot_id {
			Some(id) => {
				let account = next
					.iter_mut()
					.find(|account| account.id == id)
					.ok_or(AccountError::NotFound)?;
				account.account_id = draft.account_id;
				account.label = draft.label;
				account.network_bypass = network_bypass;
				id
			}
			None => {
				if next.len() == MAX_ACCOUNTS {
					return Err(AccountError::TooManyAccounts);
				}
				let id = generate_slot_id()?;
				next.push(AccountSlot {
					id: id.clone(),
					account_id: draft.account_id,
					label: draft.label,
					network_bypass,
				});
				id
			}
		};
		self.save(&next)?;
		self.accounts = next;
		Ok(id)
	}

	/// Starts an isolated copy of the current executable and returns its process ID.
	pub fn start(&mut self, slot_id: &str) -> Result<u32, AccountError> {
		self.reap();
		if self.children.contains_key(slot_id) {
			return Err(AccountError::AlreadyRunning);
		}
		let mut command = self.command(slot_id)?;
		let child = command
			.spawn()
			.map_err(|error| AccountError::LaunchFailed(error.to_string()))?;
		let pid = child.id();
		self.children.insert(slot_id.to_owned(), child);
		Ok(pid)
	}

	/// Re-launches a running slot with identical isolation. The single-instance forwarder asks
	/// the existing child to show itself, then exits. A helper thread reaps that short-lived child.
	#[cfg(any(target_os = "windows", target_os = "linux"))]
	pub fn show(&mut self, slot_id: &str) -> Result<(), AccountError> {
		self.reap();
		if !self.children.contains_key(slot_id) {
			return Err(AccountError::NotRunning);
		}
		let child = self
			.command(slot_id)?
			.spawn()
			.map_err(|error| AccountError::LaunchFailed(error.to_string()))?;
		std::thread::spawn(move || {
			let mut child = child;
			let _ = child.wait();
		});
		Ok(())
	}

	/// Other platforms have no per-slot window-forwarding hook; never open a duplicate instead.
	#[cfg(not(any(target_os = "windows", target_os = "linux")))]
	pub fn show(&mut self, _slot_id: &str) -> Result<(), AccountError> {
		Err(AccountError::ShowUnsupported)
	}

	/// Terminates and waits for a child started by this manager. Slots from an earlier supervisor
	/// process are reported as stopped rather than attaching to unrelated processes by saved PID.
	pub fn stop(&mut self, slot_id: &str) -> Result<(), AccountError> {
		self.reap();
		let child = self
			.children
			.get_mut(slot_id)
			.ok_or(AccountError::NotRunning)?;
		child
			.kill()
			.map_err(|error| AccountError::StopFailed(error.to_string()))?;
		child
			.wait()
			.map_err(|error| AccountError::StopFailed(error.to_string()))?;
		self.children.remove(slot_id);
		Ok(())
	}

	/// Removes only the slot's registry entry. Its isolated data directory is deliberately left
	/// intact so removal never implicitly deletes credentials or other local application data.
	pub fn remove(&mut self, slot_id: &str) -> Result<(), AccountError> {
		self.reap();
		if self.children.contains_key(slot_id) {
			return Err(AccountError::AlreadyRunning);
		}
		let next: Vec<_> = self
			.accounts
			.iter()
			.filter(|account| account.id != slot_id)
			.cloned()
			.collect();
		if next.len() == self.accounts.len() {
			return Err(AccountError::NotFound);
		}
		self.save(&next)?;
		self.accounts = next;
		Ok(())
	}

	pub fn status(&mut self) -> Vec<AccountStatusEntry<'_>> {
		self.reap();
		self.accounts
			.iter()
			.map(|account| AccountStatusEntry {
				slot_id: &account.id,
				status: self
					.children
					.get(&account.id)
					.map_or(AccountStatus::Stopped, |child| AccountStatus::Running {
						pid: child.id(),
					}),
			})
			.collect()
	}

	fn slot_root(&self, slot_id: &str) -> PathBuf {
		self.root.join("kingmaps-accounts").join(slot_id)
	}

	/// The per-slot discovery file used by the embedded MCP server and external discovery clients.
	pub fn discovery_path(&self, slot_id: &str) -> Result<PathBuf, AccountError> {
		if !self.accounts.iter().any(|account| account.id == slot_id) {
			return Err(AccountError::NotFound);
		}
		Ok(self.slot_root(slot_id).join("mcp").join("discovery.json"))
	}

	/// One device-local CRM database shared by all account workers; it contains no login token.
	pub fn shared_crm_path(&self) -> PathBuf {
		self.root.join("kingmaps.sqlite3")
	}

	fn command(&self, slot_id: &str) -> Result<Command, AccountError> {
		let account = self
			.accounts
			.iter()
			.find(|account| account.id == slot_id)
			.ok_or(AccountError::NotFound)?;
		let executable = std::env::current_exe()
			.map_err(|error| AccountError::LaunchFailed(error.to_string()))?;
		self.command_for(account, executable)
	}

	fn command_for(
		&self,
		account: &AccountSlot,
		executable: PathBuf,
	) -> Result<Command, AccountError> {
		let slot_root = self.slot_root(&account.id);
		let data_dir = slot_root.join("data");
		let discovery = self.discovery_path(&account.id)?;
		create_private_dir(&data_dir)?;
		create_private_dir(
			discovery
				.parent()
				.ok_or(AccountError::InvalidConfig("discovery path has no parent"))?,
		)?;
		let routing = serde_json::to_string(&account.network_bypass)
			.map_err(|_| AccountError::InvalidConfig("routing serialization failed"))?;
		let mut command = Command::new(executable);
		command
			.env("SEREIN_DATA_DIR", data_dir)
			.env("SEREIN_MCP_DISCOVERY", &discovery)
			.env("SEREIN_MCP_PORT", "0")
			.env("SEREIN_INSTANCE_ID", &account.id)
			.env("SEREIN_ACCOUNT_SLOT", &account.id)
			.env("SEREIN_KINGMAPS_DB", self.shared_crm_path())
			.env(NETWORK_BYPASS_ENV, routing)
			// Never share an inherited MCP bearer token between account processes.
			.env_remove("SEREIN_MCP_TOKEN")
			.stdin(Stdio::null())
			.stdout(Stdio::null())
			.stderr(Stdio::null());
		Ok(command)
	}

	fn save(&self, accounts: &[AccountSlot]) -> Result<(), AccountError> {
		create_private_dir(&self.root)?;
		let bytes = serde_json::to_vec_pretty(&StoredConfig {
			version: CONFIG_VERSION,
			accounts: BoundedAccounts(accounts.to_vec()),
		})
		.map_err(|_| AccountError::InvalidConfig("serialization failed"))?;
		atomic_write(&config_path(&self.root), &bytes)
	}

	fn reap(&mut self) {
		self.children
			.retain(|_, child| !matches!(child.try_wait(), Ok(Some(_))));
	}
}

fn config_path(root: &Path) -> PathBuf {
	root.join("kingmaps-accounts.json")
}

fn generate_slot_id() -> Result<String, AccountError> {
	let mut random = [0_u8; SLOT_ID_LEN / 2];
	getrandom::fill(&mut random).map_err(|_| AccountError::RandomUnavailable)?;
	Ok(random.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn valid_slot_id(id: &str) -> bool {
	id.len() == SLOT_ID_LEN && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn validate_account_id(id: Option<&str>) -> Result<(), AccountError> {
	if id.is_some_and(|id| {
		id.is_empty()
			|| id.len() > MAX_ACCOUNT_ID_LEN
			|| !id
				.bytes()
				.all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
	}) {
		return Err(AccountError::InvalidAccountId);
	}
	Ok(())
}

fn validate_label(label: Option<&str>) -> Result<(), AccountError> {
	if label.is_some_and(|label| {
		label.chars().count() > MAX_LABEL_CHARS || label.chars().any(char::is_control)
	}) {
		return Err(AccountError::InvalidLabel);
	}
	Ok(())
}

fn validate_accounts(accounts: &[AccountSlot]) -> Result<(), AccountError> {
	if accounts.len() > MAX_ACCOUNTS {
		return Err(AccountError::InvalidConfig("too many slots"));
	}
	for (index, account) in accounts.iter().enumerate() {
		if !valid_slot_id(&account.id)
			|| accounts[..index].iter().any(|other| other.id == account.id)
		{
			return Err(AccountError::InvalidConfig("invalid or duplicate slot ID"));
		}
		validate_account_id(account.account_id.as_deref())?;
		validate_label(account.label.as_deref())?;
		if account.network_bypass.proxy_url.contains('@')
			|| account.network_bypass.doh_url.contains('@')
		{
			return Err(AccountError::InvalidConfig(
				"credentials are not stored in JSON",
			));
		}
		account
			.network_bypass
			.validate()
			.map_err(AccountError::InvalidNetwork)?;
	}
	Ok(())
}

fn read_config(path: &Path) -> Result<Option<Vec<AccountSlot>>, AccountError> {
	let file = match fs::File::open(path) {
		Ok(file) => file,
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
		Err(error) => return Err(AccountError::StorageUnavailable(error.to_string())),
	};
	let mut bytes = Vec::new();
	file.take(MAX_CONFIG_BYTES + 1)
		.read_to_end(&mut bytes)
		.map_err(|error| AccountError::StorageUnavailable(error.to_string()))?;
	if bytes.len() as u64 > MAX_CONFIG_BYTES {
		return Err(AccountError::InvalidConfig("file too large"));
	}
	let config: StoredConfig = serde_json::from_slice(&bytes)
		.map_err(|_| AccountError::InvalidConfig("malformed JSON"))?;
	if config.version != CONFIG_VERSION {
		return Err(AccountError::InvalidConfig("unsupported version"));
	}
	validate_accounts(&config.accounts.0)?;
	Ok(Some(config.accounts.0))
}

fn create_private_dir(path: &Path) -> Result<(), AccountError> {
	let result = {
		#[cfg(unix)]
		{
			use std::os::unix::fs::DirBuilderExt;
			fs::DirBuilder::new()
				.recursive(true)
				.mode(0o700)
				.create(path)
		}
		#[cfg(not(unix))]
		{
			fs::create_dir_all(path)
		}
	};
	result.map_err(|error| AccountError::StorageUnavailable(error.to_string()))
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), AccountError> {
	let parent = path.parent().ok_or(AccountError::InvalidConfig(
		"configuration path has no parent",
	))?;
	let temporary = parent.join(format!(".kingmaps-accounts.{}.tmp", generate_slot_id()?));
	let result = (|| {
		let mut options = fs::OpenOptions::new();
		options.write(true).create_new(true);
		#[cfg(unix)]
		{
			use std::os::unix::fs::OpenOptionsExt;
			options.mode(0o600);
		}
		let mut file = options
			.open(&temporary)
			.map_err(|error| AccountError::StorageUnavailable(error.to_string()))?;
		file.write_all(bytes)
			.and_then(|()| file.sync_all())
			.map_err(|error| AccountError::StorageUnavailable(error.to_string()))?;
		drop(file);
		fs::rename(&temporary, path)
			.map_err(|error| AccountError::StorageUnavailable(error.to_string()))?;
		#[cfg(unix)]
		fs::File::open(parent)
			.and_then(|directory| directory.sync_all())
			.map_err(|error| AccountError::StorageUnavailable(error.to_string()))?;
		Ok(())
	})();
	if result.is_err() {
		let _ = fs::remove_file(&temporary);
	}
	result
}

#[cfg(test)]
mod tests {
	use super::*;
	use model::NetworkBypassMode;

	struct TestRoot(PathBuf);
	impl TestRoot {
		fn new(name: &str) -> Self {
			let root = std::env::temp_dir().join(format!(
				"serein-account-manager-{name}-{}",
				generate_slot_id().unwrap()
			));
			Self(root)
		}
	}
	impl Drop for TestRoot {
		fn drop(&mut self) {
			let _ = fs::remove_dir_all(&self.0);
		}
	}

	fn draft(label: &str, network_bypass: NetworkBypass) -> AccountDraft {
		AccountDraft {
			label: Some(label.to_owned()),
			network_bypass,
			..AccountDraft::default()
		}
	}

	#[test]
	fn routing_is_validated_and_credentials_stay_out_of_persistence() {
		let root = TestRoot::new("routing");
		let mut manager = AccountManager::load_from(root.0.clone()).unwrap();
		let invalid = NetworkBypass {
			mode: NetworkBypassMode::CustomProxy,
			proxy_url: "not a proxy".into(),
			..NetworkBypass::default()
		};
		assert!(matches!(
			manager.upsert(draft("bad route", invalid)),
			Err(AccountError::InvalidNetwork(_))
		));
		let credentials = NetworkBypass {
			mode: NetworkBypassMode::CustomProxy,
			proxy_url: "socks5://user:password@127.0.0.1:1080".into(),
			..NetworkBypass::default()
		};
		assert!(matches!(
			manager.upsert(draft("credentials", credentials)),
			Err(AccountError::InvalidNetwork(_))
		));
		let valid = NetworkBypass {
			mode: NetworkBypassMode::CustomProxy,
			proxy_url: "socks5h://127.0.0.1:1080".into(),
			..NetworkBypass::default()
		};
		let id = manager.upsert(draft("valid route", valid.clone())).unwrap();
		let loaded = AccountManager::load_from(root.0.clone()).unwrap();
		assert_eq!(loaded.list()[0].network_bypass(), &valid);
		assert_eq!(loaded.list()[0].id(), id);
		let json = fs::read_to_string(config_path(&root.0)).unwrap();
		assert!(!json.contains("password"));
		assert!(!json.contains("user:password"));
	}

	#[test]
	fn persistence_is_bounded_and_reload_rejects_excess_slots() {
		let root = TestRoot::new("bounds");
		let mut manager = AccountManager::load_from(root.0.clone()).unwrap();
		let mut ids = Vec::new();
		for index in 0..MAX_ACCOUNTS {
			ids.push(
				manager
					.upsert(draft(&format!("account {index}"), NetworkBypass::default()))
					.unwrap(),
			);
		}
		assert!(matches!(
			manager.upsert(draft("one too many", NetworkBypass::default())),
			Err(AccountError::TooManyAccounts)
		));
		assert_eq!(
			AccountManager::load_from(root.0.clone())
				.unwrap()
				.list()
				.len(),
			MAX_ACCOUNTS
		);
		assert!(ids.iter().all(|id| valid_slot_id(id)));
		assert!(ids.windows(2).all(|pair| pair[0] != pair[1]));

		let oversized = serde_json::json!({
			"version": CONFIG_VERSION,
			"accounts": (0..=MAX_ACCOUNTS).map(|index| serde_json::json!({
				"id": format!("{index:032x}"),
				"network_bypass": NetworkBypass::default(),
			})).collect::<Vec<_>>()
		});
		fs::write(
			config_path(&root.0),
			serde_json::to_vec(&oversized).unwrap(),
		)
		.unwrap();
		assert!(matches!(
			AccountManager::load_from(root.0.clone()),
			Err(AccountError::InvalidConfig("too many account slots"))
				| Err(AccountError::InvalidConfig("malformed JSON"))
		));
	}

	#[test]
	fn every_slot_gets_distinct_data_discovery_and_instance_configuration() {
		let root = TestRoot::new("isolation");
		let mut manager = AccountManager::load_from(root.0.clone()).unwrap();
		let first = manager
			.upsert(draft("first", NetworkBypass::default()))
			.unwrap();
		let second = manager
			.upsert(draft("second", NetworkBypass::default()))
			.unwrap();
		let first_discovery = manager.discovery_path(&first).unwrap();
		assert_eq!(manager.shared_crm_path(), root.0.join("kingmaps.sqlite3"));
		assert!(matches!(
			manager.discovery_path("missing"),
			Err(AccountError::NotFound)
		));
		let executable = root.0.join("serein-test-executable");
		let first = manager
			.command_for(
				manager.list().iter().find(|slot| slot.id == first).unwrap(),
				executable.clone(),
			)
			.unwrap();
		let second = manager
			.command_for(
				manager
					.list()
					.iter()
					.find(|slot| slot.id == second)
					.unwrap(),
				executable,
			)
			.unwrap();
		let environment = |command: &Command| {
			command
				.get_envs()
				.map(|(key, value)| {
					(
						key.to_string_lossy().into_owned(),
						value.map(|value| value.to_string_lossy().into_owned()),
					)
				})
				.collect::<BTreeMap<_, _>>()
		};
		let first = environment(&first);
		let second = environment(&second);
		assert_eq!(
			first["SEREIN_MCP_DISCOVERY"].as_deref(),
			first_discovery.to_str()
		);
		assert_eq!(
			first["SEREIN_KINGMAPS_DB"].as_deref(),
			manager.shared_crm_path().to_str()
		);
		for values in [&first, &second] {
			assert_eq!(
				values
					.get("SEREIN_MCP_PORT")
					.and_then(|value| value.as_deref()),
				Some("0")
			);
			assert!(values.contains_key(NETWORK_BYPASS_ENV));
			assert!(values.contains_key("SEREIN_MCP_TOKEN"));
			assert_eq!(values["SEREIN_MCP_TOKEN"], None);
		}
		assert_ne!(first["SEREIN_DATA_DIR"], second["SEREIN_DATA_DIR"]);
		assert_ne!(
			first["SEREIN_MCP_DISCOVERY"],
			second["SEREIN_MCP_DISCOVERY"]
		);
		assert_ne!(first["SEREIN_INSTANCE_ID"], second["SEREIN_INSTANCE_ID"]);
		assert!(
			first["SEREIN_DATA_DIR"]
				.as_ref()
				.is_some_and(|path| Path::new(path).starts_with(root.0.join("kingmaps-accounts")))
		);
	}
}
