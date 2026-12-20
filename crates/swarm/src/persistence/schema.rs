//! Versioned snapshot schema, validation, loading, and atomic writes.

use std::{
	fs::{self, OpenOptions},
	io::{self, Write},
	path::Path,
	sync::atomic::{AtomicU64, Ordering},
};

// Opening the parent directory to sync it is a Unix way of making a rename durable.
#[cfg(unix)]
use std::fs::File;

use serde::{Deserialize, Serialize};

use crate::convoy::{Convoy, EscalationRecord};
use refinery_base::Error;
use refinery_base::error::Context as _;

/// Snapshot schema version. Unknown versions are rejected instead of being interpreted.
pub(crate) const SNAPSHOT_VERSION: u32 = 1;
pub(super) const SNAPSHOT_FILE_NAME: &str = "convoys.json";
/// Hard ceiling before parsing a snapshot to avoid unbounded allocation on corrupt state.
const MAX_SNAPSHOT_BYTES: u64 = 32 * 1024 * 1024;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Mutable state persisted verbatim in the snapshot envelope.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConvoyStore {
	#[serde(default)]
	pub(crate) convoys: Vec<Convoy>,
	#[serde(default)]
	pub(crate) escalations: Vec<EscalationRecord>,
	#[serde(default)]
	pub(crate) next_convoy_num: u64,
	#[serde(default)]
	pub(crate) next_escalation_id: u64,
	/// Convoys whose automatic advancement is durably paused; an absent id means running.
	#[serde(default)]
	pub(crate) paused_convoys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct SnapshotFile {
	pub(super) version: u32,
	#[serde(default)]
	pub(super) convoys: Vec<Convoy>,
	#[serde(default)]
	pub(super) escalations: Vec<EscalationRecord>,
	#[serde(default)]
	pub(super) next_convoy_num: u64,
	#[serde(default)]
	pub(super) next_escalation_id: u64,
	/// Convoys whose automatic advancement is durably paused; an absent id means running.
	#[serde(default)]
	pub(super) paused_convoys: Vec<String>,
}

impl From<&ConvoyStore> for SnapshotFile {
	fn from(store: &ConvoyStore) -> Self {
		Self {
			version: SNAPSHOT_VERSION,
			convoys: store.convoys.clone(),
			escalations: store.escalations.clone(),
			next_convoy_num: store.next_convoy_num,
			next_escalation_id: store.next_escalation_id,
			paused_convoys: store.paused_convoys.clone(),
		}
	}
}

impl From<SnapshotFile> for ConvoyStore {
	fn from(file: SnapshotFile) -> Self {
		Self {
			convoys: file.convoys,
			escalations: file.escalations,
			next_convoy_num: file.next_convoy_num,
			next_escalation_id: file.next_escalation_id,
			paused_convoys: file.paused_convoys,
		}
	}
}

pub(super) fn load_snapshot(path: &Path) -> Result<Option<SnapshotFile>, Error> {
	let metadata = match fs::symlink_metadata(path) {
		Ok(metadata) => metadata,
		Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
		Err(e) => {
			return Err(
				format!("cannot inspect convoy snapshot `{}`: {e}", path.display()).into(),
			);
		}
	};
	if !metadata.file_type().is_file() {
		return Err(format!(
			"convoy snapshot `{}` is not a regular file; refusing to overwrite it",
			path.display()
		)
		.into());
	}
	if metadata.len() > MAX_SNAPSHOT_BYTES {
		return Err(format!(
			"convoy snapshot `{}` is {} bytes (limit {}); refusing to parse or overwrite it",
			path.display(),
			metadata.len(),
			MAX_SNAPSHOT_BYTES
		)
		.into());
	}
	let bytes =
		fs::read(path).context(format!("cannot read convoy snapshot `{}`", path.display()))?;
	if bytes.len() as u64 > MAX_SNAPSHOT_BYTES {
		return Err(format!(
			"convoy snapshot `{}` exceeds the size limit; refusing to overwrite it",
			path.display()
		)
		.into());
	}
	let snapshot: SnapshotFile = serde_json::from_slice(&bytes).map_err(|e| {
		format!(
			"malformed convoy snapshot `{}`: {e}. Move the file aside and restart to create a fresh snapshot; it was left untouched.",
			path.display()
		)
	})?;
	validate_snapshot(&snapshot, path)?;
	Ok(Some(snapshot))
}

fn validate_snapshot(snapshot: &SnapshotFile, path: &Path) -> Result<(), Error> {
	if snapshot.version != SNAPSHOT_VERSION {
		return Err(format!(
			"convoy snapshot `{}` has unsupported version {} (expected {SNAPSHOT_VERSION}); upgrade the harness or move the file aside before restarting; it was left untouched",
			path.display(),
			snapshot.version
		).into());
	}
	let mut convoy_ids = std::collections::HashSet::new();
	for convoy in &snapshot.convoys {
		if convoy.id.trim().is_empty() || !convoy_ids.insert(convoy.id.as_str()) {
			return Err(format!(
				"malformed convoy snapshot `{}`: empty or duplicate convoy id `{}`",
				path.display(),
				convoy.id
			)
			.into());
		}
		let mut task_ids = std::collections::HashSet::new();
		for task in &convoy.tasks {
			if task.id.trim().is_empty() || !task_ids.insert(task.id.as_str()) {
				return Err(format!(
					"malformed convoy snapshot `{}`: empty or duplicate task id `{}` in convoy `{}`",
					path.display(),
					task.id,
					convoy.id
				)
				.into());
			}
		}
	}
	let mut escalation_ids = std::collections::HashSet::new();
	for escalation in &snapshot.escalations {
		if !escalation_ids.insert(escalation.id) {
			return Err(format!(
				"malformed convoy snapshot `{}`: duplicate escalation id {}",
				path.display(),
				escalation.id
			)
			.into());
		}
	}
	Ok(())
}

/// Write a complete snapshot atomically via a unique temp file, `fsync`, rename, and parent sync.
pub(super) fn write_snapshot_atomic(
	path: &Path,
	snapshot: &SnapshotFile,
) -> Result<(), Error> {
	let parent = path.parent().ok_or_else(|| {
		format!(
			"convoy snapshot `{}` has no parent directory",
			path.display()
		)
	})?;
	fs::create_dir_all(parent).map_err(|e| {
		format!(
			"cannot create convoy state directory `{}`: {e}",
			parent.display()
		)
	})?;
	let mut bytes =
		serde_json::to_vec_pretty(snapshot).context("cannot serialize convoy snapshot")?;
	bytes.push(b'\n');

	let name = path
		.file_name()
		.and_then(|n| n.to_str())
		.ok_or_else(|| format!("invalid convoy snapshot path `{}`", path.display()))?;
	let unique = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
	let temp = parent.join(format!(".{name}.{}.{}.tmp", std::process::id(), unique));
	let result = (|| -> Result<(), Error> {
		// The snapshot holds every convoy and escalation of this machine, in plain text, so it
		// is private from its first byte; the rename carries the mode to the file beside it.
		let mut options = OpenOptions::new();
		options.write(true).create_new(true);
		#[cfg(unix)]
		{
			use std::os::unix::fs::OpenOptionsExt;
			options.mode(0o600);
		}
		let mut file = options
			.open(&temp)
			.context(format!("cannot create temp snapshot `{}`", temp.display()))?;
		file.write_all(&bytes)
			.context(format!("cannot write temp snapshot `{}`", temp.display()))?;
		file.sync_all()
			.context(format!("cannot fsync temp snapshot `{}`", temp.display()))?;
		drop(file);
		fs::rename(&temp, path).map_err(|e| {
			format!(
				"cannot atomically replace convoy snapshot `{}`: {e}",
				path.display()
			)
		})?;
		sync_parent(parent);
		Ok(())
	})();
	if result.is_err() {
		let _ = fs::remove_file(&temp);
	}
	result
}

#[cfg(unix)]
fn sync_parent_unix(parent: &Path) {
	if let Ok(dir) = File::open(parent) {
		let _ = dir.sync_all();
	}
}

#[allow(dead_code)]
fn sync_parent_other(_parent: &Path) {}

#[cfg(not(unix))]
use self::sync_parent_other as sync_parent;
#[cfg(unix)]
use self::sync_parent_unix as sync_parent;
