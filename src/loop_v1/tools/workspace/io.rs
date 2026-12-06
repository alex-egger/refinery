//! Bounded reads, atomic writes, binary sniffing, and anchored line reads for workspace tools.

use std::{
	fs,
	io::{Read, Write},
	path::{Path, PathBuf},
	sync::atomic::{AtomicU64, Ordering},
};

use rig::tool::ToolExecutionError;

use crate::loop_v1::paths::CanonicalizeExt;

use super::anchors::{line_hash, split_file_lines};
use super::resolve::{
	display_relative, ensure_workspace_read_allowed, ensure_workspace_write_allowed,
	is_secret_path,
};
use super::workspace_root;
#[cfg(test)]
use std::env;

/// Hard per-file byte limit (8 MiB) for interactive read/search/edit tools to prevent RAM spikes.
pub(crate) const MAX_TOOL_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// Maximum prefix inspected for NUL bytes when filtering binary files.
const BINARY_SNIFF_BYTES: usize = 8 * 1024;

pub(super) static ATOMIC_TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Read file bytes only if the file size does not exceed `max_bytes`, preventing OOM on huge files.
pub(crate) fn read_bounded_bytes(
	path: &Path,
	max_bytes: u64,
) -> Result<Vec<u8>, ToolExecutionError> {
	let meta = fs::metadata(path).map_err(|e| ToolExecutionError::other(e.to_string()))?;
	if meta.len() > max_bytes {
		return Err(ToolExecutionError::other(format!(
			"'{}' is {:.1} MiB, exceeding the {:.1} MiB tool safety limit",
			display_relative(path),
			meta.len() as f64 / (1024.0 * 1024.0),
			max_bytes as f64 / (1024.0 * 1024.0),
		)));
	}
	fs::read(path).map_err(|e| ToolExecutionError::other(e.to_string()))
}

/// Read UTF-8 text from `path` with a single file-descriptor open, 8 KiB stack binary prefix
/// sniff before full heap allocation, and `max_bytes` size enforcement.
pub(crate) fn read_bounded_utf8(
	path: &Path,
	max_bytes: u64,
) -> Result<String, ToolExecutionError> {
	let mut file =
		fs::File::open(path).map_err(|e| ToolExecutionError::other(e.to_string()))?;
	let meta = file
		.metadata()
		.map_err(|e| ToolExecutionError::other(e.to_string()))?;
	let len = meta.len();
	if len > max_bytes {
		return Err(ToolExecutionError::other(format!(
			"'{}' is {:.1} MiB, exceeding the {:.1} MiB tool safety limit",
			display_relative(path),
			len as f64 / (1024.0 * 1024.0),
			max_bytes as f64 / (1024.0 * 1024.0),
		)));
	}

	let mut prefix = [0u8; BINARY_SNIFF_BYTES];
	let mut sniffed = 0usize;
	while sniffed < BINARY_SNIFF_BYTES {
		let n = file
			.read(&mut prefix[sniffed..])
			.map_err(|e| ToolExecutionError::other(e.to_string()))?;
		if n == 0 {
			break;
		}
		sniffed += n;
	}
	if prefix[..sniffed].contains(&0) {
		return Err(ToolExecutionError::other(format!(
			"'{}' appears to be a binary file",
			display_relative(path)
		)));
	}

	let mut bytes = Vec::with_capacity((len as usize).max(sniffed));
	bytes.extend_from_slice(&prefix[..sniffed]);
	if sniffed == BINARY_SNIFF_BYTES {
		file.read_to_end(&mut bytes)
			.map_err(|e| ToolExecutionError::other(e.to_string()))?;
		if (bytes.len() as u64) > max_bytes {
			return Err(ToolExecutionError::other(format!(
				"'{}' is {:.1} MiB, exceeding the {:.1} MiB tool safety limit",
				display_relative(path),
				bytes.len() as f64 / (1024.0 * 1024.0),
				max_bytes as f64 / (1024.0 * 1024.0),
			)));
		}
	}

	String::from_utf8(bytes).map_err(|_| {
		ToolExecutionError::other(format!(
			"'{}' is not valid UTF-8 text",
			display_relative(path)
		))
	})
}

/// Atomically write `contents` to `path` via a sibling temporary file + `fs::rename`,
/// preventing half-truncated source files on crash, cancellation, or concurrent reads.
pub(crate) fn atomic_write_file(
	path: &Path,
	contents: &[u8],
) -> Result<(), ToolExecutionError> {
	ensure_workspace_write_allowed(path)?;
	let parent = path.parent().ok_or_else(|| {
		ToolExecutionError::other(format!(
			"cannot determine parent directory for '{}'",
			display_relative(path)
		))
	})?;
	if !parent.exists() {
		fs::create_dir_all(parent).map_err(|e| ToolExecutionError::other(e.to_string()))?;
	}

	let existing_perms = fs::metadata(path).ok().map(|m| m.permissions());
	let base_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
	let seq = ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
	let tmp_path = parent.join(format!(
		".{base_name}.loop-tmp-{}-{seq}",
		std::process::id()
	));

	let write_res = (|| -> std::io::Result<()> {
		let mut file = fs::OpenOptions::new()
			.write(true)
			.create_new(true)
			.open(&tmp_path)?;
		file.write_all(contents)?;
		file.flush()?;
		if let Some(perms) = existing_perms {
			let _ = file.set_permissions(perms);
		}
		drop(file);
		fs::rename(&tmp_path, path)
	})();

	if let Err(err) = write_res {
		let _ = fs::remove_file(&tmp_path);
		return Err(ToolExecutionError::other(format!(
			"{}: {err}",
			display_relative(path)
		)));
	}

	Ok(())
}

/// Resolve a compiler/panic file path and return its relative path + `LINE#HASH|text`.
pub(crate) fn read_workspace_anchored_line(
	compiler_path: &str,
	line_no: usize,
) -> Option<(String, String)> {
	if line_no == 0 {
		return None;
	}
	let active_root = workspace_root();
	let raw_path = Path::new(compiler_path.trim());
	let candidates: [Option<PathBuf>; 3] = [
		Some(if raw_path.is_absolute() {
			raw_path.to_path_buf()
		} else {
			active_root.join(raw_path)
		}),
		active_root.parent().map(|p| p.join(raw_path)),
		active_root
			.file_name()
			.and_then(|crate_dir| raw_path.strip_prefix(crate_dir).ok())
			.map(|stripped| active_root.join(stripped)),
	];

	let canon = candidates
		.into_iter()
		.flatten()
		.find_map(|cand| cand.canonicalize_plain().ok())?;

	if !canon.starts_with(&active_root)
		|| !canon.is_file()
		|| is_secret_path(&canon)
		|| ensure_workspace_read_allowed(&canon).is_err()
	{
		return None;
	}

	let content = read_bounded_utf8(&canon, MAX_TOOL_FILE_BYTES).ok()?;
	let split = split_file_lines(&content);
	let line_text = *split.lines.get(line_no - 1)?;
	let rel = display_relative(&canon);
	let anchored = format!("{line_no}#{}|{line_text}", line_hash(line_text));
	Some((rel, anchored))
}

/// Fast heuristic check for binary buffers by scanning up to the first 8 KiB for NUL bytes.
#[inline]
pub(crate) fn has_nul_byte(bytes: &[u8]) -> bool {
	let sample_len = bytes.len().min(BINARY_SNIFF_BYTES);
	bytes[..sample_len].contains(&0)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn read_bounded_utf8_sniffs_binary_prefix_and_reads_large_utf8() {
		let tmp = env::temp_dir().join(format!(
			"loop_read_bounded_test_{}_{}",
			std::process::id(),
			ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
		));
		fs::create_dir_all(&tmp).unwrap();

		// 1. Multi-chunk UTF-8 text (> BINARY_SNIFF_BYTES) with multi-byte char straddling 8192 boundary
		let text_path = tmp.join("large_utf8.txt");
		let mut expected = "a".repeat(BINARY_SNIFF_BYTES - 1);
		expected.push('🦀'); // 4-byte UTF-8 sequence crossing byte 8191..8195
		expected.push_str(&"line\n".repeat(1000));
		fs::write(&text_path, expected.as_bytes()).unwrap();
		let got = read_bounded_utf8(&text_path, 1024 * 1024).unwrap();
		assert_eq!(got, expected);

		// 2. Binary file > BINARY_SNIFF_BYTES with NUL in first 8 KiB rejected immediately
		let bin_path = tmp.join("asset.bin");
		let mut bin_data = vec![b'x'; BINARY_SNIFF_BYTES * 4];
		bin_data[128] = 0;
		fs::write(&bin_path, &bin_data).unwrap();
		let err = read_bounded_utf8(&bin_path, 1024 * 1024).unwrap_err();
		assert!(err.to_string().contains("binary file"));

		// 3. Size cap enforced
		let cap_err = read_bounded_utf8(&text_path, 1024).unwrap_err();
		assert!(cap_err.to_string().contains("safety limit"));

		let _ = fs::remove_dir_all(&tmp);
	}
}
