//! The least of the zip format: enough to unpack the image engine's release archive. The archive
//! is checked against its checksum before anything in it is read.

use std::{
	io::{Read, Seek, SeekFrom, Write},
	path::{Path, PathBuf},
};

use flate2::{CrcReader, read::DeflateDecoder};

const END: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
const DIRECTORY: [u8; 4] = [0x50, 0x4b, 0x01, 0x02];
const FILE: [u8; 4] = [0x50, 0x4b, 0x03, 0x04];
/// The end record is at most this long, comment included.
const END_LONGEST: u64 = 22 + 65_535;

/// A file in the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
	pub name: String,
	/// Whether the archive marks it as one to run.
	pub executable: bool,
	/// Where its bytes start, after the header the archive keeps beside them.
	data_at: u64,
	compressed: u64,
	pub size: u64,
	crc32: u32,
	deflated: bool,
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
	u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
	u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// The archive's files, in the order its directory lists them.
pub(crate) fn directory(archive: &mut (impl Read + Seek)) -> Result<Vec<Entry>, String> {
	let length = archive
		.seek(SeekFrom::End(0))
		.map_err(|e| format!("could not read the archive: {e}"))?;
	let tail_length = length.min(END_LONGEST);
	let mut tail = vec![0; tail_length as usize];
	archive
		.seek(SeekFrom::Start(length - tail_length))
		.map_err(|e| format!("could not read the archive: {e}"))?;
	archive
		.read_exact(&mut tail)
		.map_err(|e| format!("could not read the archive: {e}"))?;
	// The end record is the last thing in the archive, so its comment ends where the file does.
	let end = (0..=tail.len().saturating_sub(22))
		.rev()
		.find(|at| {
			tail[*at..*at + 4] == END
				&& at + 22 + usize::from(u16_at(&tail, at + 20)) == tail.len()
		})
		.ok_or("the engine's archive has no end record: not a zip file")?;
	let listed = usize::from(u16_at(&tail, end + 10));
	let directory_at = u64::from(u32_at(&tail, end + 16));
	if listed == 0xFFFF || directory_at == 0xFFFF_FFFF {
		return Err(
			"the engine's archive is a zip64 one, which is more than this reads".to_string(),
		);
	}
	let directory_length = u64::from(u32_at(&tail, end + 12));
	let mut directory = vec![0; directory_length as usize];
	archive
		.seek(SeekFrom::Start(directory_at))
		.map_err(|e| format!("could not read the archive: {e}"))?;
	archive
		.read_exact(&mut directory)
		.map_err(|e| format!("could not read the archive: {e}"))?;

	let mut entries = Vec::new();
	let mut at = 0;
	for _ in 0..listed {
		if directory
			.get(at..at + 46)
			.is_none_or(|head| head[..4] != DIRECTORY)
		{
			return Err(
				"the engine's archive lists its files in a form this does not read"
					.to_string(),
			);
		}
		let name_length = usize::from(u16_at(&directory, at + 28));
		let after_name = at + 46 + name_length;
		let name = directory
			.get(at + 46..after_name)
			.and_then(|name| std::str::from_utf8(name).ok())
			.filter(|name| safe_path(name).is_some())
			.map(str::to_string);
		let mode = u32_at(&directory, at + 38) >> 16;
		// A link is not written: what it points at is not in the archive to check.
		let is_link = mode & 0o170_000 == 0o120_000;
		if let Some(name) = name.filter(|name| !name.ends_with('/') && !is_link) {
			entries.push(Entry {
				name,
				executable: mode & 0o111 != 0,
				data_at: u64::from(u32_at(&directory, at + 42)),
				compressed: u64::from(u32_at(&directory, at + 20)),
				size: u64::from(u32_at(&directory, at + 24)),
				crc32: u32_at(&directory, at + 16),
				deflated: u16_at(&directory, at + 10) == 8,
			});
		}
		at = after_name
			+ usize::from(u16_at(&directory, at + 30))
			+ usize::from(u16_at(&directory, at + 32));
	}
	Ok(entries)
}

/// A name from the archive as a path under a directory of ours, or `None` when it would not stay
/// there.
fn safe_path(name: &str) -> Option<PathBuf> {
	let mut path = PathBuf::new();
	for part in name.split('/') {
		let plain = !part.is_empty()
			&& part != "."
			&& part != ".."
			&& !part.contains(['\\', ':'])
			&& !part.chars().any(char::is_control);
		if !plain {
			return None;
		}
		path.push(part);
	}
	Some(path)
}

/// Write `entry` from the archive to `dest`, and say so unless it is the file it claims to be.
pub(crate) fn unpack(
	archive: &mut (impl Read + Seek),
	entry: &Entry,
	dest: &Path,
) -> Result<(), String> {
	let mut head = [0; 30];
	archive
		.seek(SeekFrom::Start(entry.data_at))
		.map_err(|e| format!("could not read the archive: {e}"))?;
	archive
		.read_exact(&mut head)
		.map_err(|e| format!("could not read the archive: {e}"))?;
	if head[..4] != FILE {
		return Err(format!("{} is not where the archive says", entry.name));
	}
	let data_at =
		entry.data_at + 30 + u64::from(u16_at(&head, 26)) + u64::from(u16_at(&head, 28));
	archive
		.seek(SeekFrom::Start(data_at))
		.map_err(|e| format!("could not read the archive: {e}"))?;
	if let Some(parent) = dest.parent() {
		std::fs::create_dir_all(parent)
			.map_err(|e| format!("could not create {}: {e}", parent.display()))?;
	}
	let mut file = std::fs::File::create(dest)
		.map_err(|e| format!("could not write {}: {e}", dest.display()))?;
	// The archive's sum is of the file as it is written, not of the bytes as they are kept.
	let compressed = (&mut *archive).take(entry.compressed);
	let mut source = CrcReader::new(if entry.deflated {
		Box::new(DeflateDecoder::new(compressed)) as Box<dyn Read>
	} else {
		Box::new(compressed) as Box<dyn Read>
	});
	let copied = std::io::copy(&mut source, &mut file)
		.and_then(|copied| file.flush().map(|()| copied))
		.map_err(|e| format!("could not write {}: {e}", dest.display()))?;
	if copied != entry.size || source.crc().sum() != entry.crc32 {
		let _ = std::fs::remove_file(dest);
		return Err(format!(
			"{} did not come out of the archive whole",
			entry.name
		));
	}
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt;
		let mode = if entry.executable { 0o755 } else { 0o644 };
		let _ = std::fs::set_permissions(dest, std::fs::Permissions::from_mode(mode));
	}
	Ok(())
}

/// The bytes of `entry`, read whole and checked against the archive's sum.
pub(crate) fn read(
	archive: &mut (impl Read + Seek),
	entry: &Entry,
	cap: u64,
) -> Result<Vec<u8>, String> {
	if entry.size > cap {
		return Err(format!(
			"{} is {} bytes; the most read at once is {cap}",
			entry.name, entry.size
		));
	}
	let mut head = [0; 30];
	archive
		.seek(SeekFrom::Start(entry.data_at))
		.map_err(|e| format!("could not read the archive: {e}"))?;
	archive
		.read_exact(&mut head)
		.map_err(|e| format!("could not read the archive: {e}"))?;
	if head[..4] != FILE {
		return Err(format!("{} is not where the archive says", entry.name));
	}
	let data_at =
		entry.data_at + 30 + u64::from(u16_at(&head, 26)) + u64::from(u16_at(&head, 28));
	archive
		.seek(SeekFrom::Start(data_at))
		.map_err(|e| format!("could not read the archive: {e}"))?;
	// The archive's sum is of the file as it is written, not of the bytes as they are kept.
	let compressed = (&mut *archive).take(entry.compressed);
	let mut source = CrcReader::new(if entry.deflated {
		Box::new(DeflateDecoder::new(compressed)) as Box<dyn Read>
	} else {
		Box::new(compressed) as Box<dyn Read>
	});
	// No more than the size the directory names is inflated: a small archive cannot say a
	// huge file.
	let mut bytes = Vec::with_capacity(entry.size.min(1 << 20) as usize);
	(&mut source)
		.take(entry.size + 1)
		.read_to_end(&mut bytes)
		.map_err(|e| format!("could not read {}: {e}", entry.name))?;
	if bytes.len() as u64 != entry.size || source.crc().sum() != entry.crc32 {
		return Err(format!(
			"{} did not come out of the archive whole",
			entry.name
		));
	}
	Ok(bytes)
}

/// An archive holding `files` as `(name, contents, executable)`, written the way the format
/// says rather than the way the reader expects: for a test that needs an Office file.
#[cfg(test)]
pub(crate) fn pack(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
	fn pair(out: &mut Vec<u8>, n: u16) {
		out.extend_from_slice(&n.to_le_bytes());
	}
	fn quad(out: &mut Vec<u8>, n: u32) {
		out.extend_from_slice(&n.to_le_bytes());
	}
	let mut out = Vec::new();
	let mut directory = Vec::new();
	for (name, contents, executable) in files {
		let mut encoder =
			flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
		encoder.write_all(contents).unwrap();
		let compressed = encoder.finish().unwrap();
		let mut crc = flate2::Crc::new();
		crc.update(contents);
		let data_at = out.len() as u32;
		out.extend_from_slice(&FILE);
		pair(&mut out, 20);
		pair(&mut out, 0);
		pair(&mut out, 8);
		pair(&mut out, 0);
		pair(&mut out, 0);
		quad(&mut out, crc.sum());
		quad(&mut out, compressed.len() as u32);
		quad(&mut out, contents.len() as u32);
		pair(&mut out, name.len() as u16);
		pair(&mut out, 0);
		out.extend_from_slice(name.as_bytes());
		out.extend_from_slice(&compressed);

		directory.extend_from_slice(&DIRECTORY);
		pair(&mut directory, 0x031E);
		pair(&mut directory, 20);
		pair(&mut directory, 0);
		pair(&mut directory, 8);
		pair(&mut directory, 0);
		pair(&mut directory, 0);
		quad(&mut directory, crc.sum());
		quad(&mut directory, compressed.len() as u32);
		quad(&mut directory, contents.len() as u32);
		pair(&mut directory, name.len() as u16);
		// No extra field, no comment, the first disk, no internal attributes.
		pair(&mut directory, 0);
		pair(&mut directory, 0);
		pair(&mut directory, 0);
		pair(&mut directory, 0);
		// The file's mode, the way a Unix-made archive keeps it.
		let mode = if *executable { 0o100_755 } else { 0o100_644 };
		quad(&mut directory, mode << 16);
		quad(&mut directory, data_at);
		directory.extend_from_slice(name.as_bytes());
	}
	let directory_at = out.len() as u32;
	out.extend_from_slice(&directory);
	out.extend_from_slice(&END);
	quad(&mut out, 0);
	pair(&mut out, files.len() as u16);
	pair(&mut out, files.len() as u16);
	quad(&mut out, directory.len() as u32);
	quad(&mut out, directory_at);
	pair(&mut out, 0);
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	use std::io::Cursor;

	#[test]
	fn an_entry_is_read_whole_within_a_cap() {
		let bytes = pack(&[("word/document.xml", b"<document/>", false)]);
		let mut cursor = Cursor::new(&bytes);
		let entry = directory(&mut cursor).unwrap().remove(0);
		assert_eq!(read(&mut cursor, &entry, 1_000).unwrap(), b"<document/>");
		assert!(
			read(&mut cursor, &entry, 3)
				.unwrap_err()
				.contains("is 11 bytes; the most read at once is 3")
		);
	}

	#[test]
	fn the_files_of_an_archive_come_out_whole() {
		let text: &[u8] = b"made in a moment, for a test";
		let long: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
		let bytes = pack(&[("sd-cli", &long, true), ("notes/readme.txt", text, false)]);
		let mut cursor = Cursor::new(&bytes);
		let entries = directory(&mut cursor).unwrap();
		assert_eq!(
			entries
				.iter()
				.map(|entry| (&*entry.name, entry.executable))
				.collect::<Vec<_>>(),
			[("sd-cli", true), ("notes/readme.txt", false)]
		);

		let dir = std::env::temp_dir().join(format!(
			"refinery-zip-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.map(|since| since.as_nanos())
				.unwrap_or_default()
		));
		let _ = std::fs::remove_dir_all(&dir);
		for entry in &entries {
			unpack(&mut cursor, entry, &dir.join(&entry.name)).unwrap();
		}
		assert_eq!(std::fs::read(dir.join("sd-cli")).unwrap(), long);
		assert_eq!(std::fs::read(dir.join("notes/readme.txt")).unwrap(), text);
		let _ = std::fs::remove_dir_all(&dir);

		// A file that is not whole where the archive says is not kept.
		let torn = Entry {
			data_at: entries[0].data_at + 4096,
			..entries[0].clone()
		};
		assert!(unpack(&mut cursor, &torn, &dir.join("sd-cli")).is_err());
		assert!(!dir.join("sd-cli").exists());
	}

	#[test]
	fn what_is_not_a_zip_file_or_not_a_plain_path_is_refused() {
		assert!(
			directory(&mut Cursor::new(b"PK\x03\x04 not an archive, with no end")).is_err()
		);
		assert_eq!(safe_path("sd-cli"), Some(PathBuf::from("sd-cli")));
		assert_eq!(
			safe_path("a/b/c.so"),
			Some(PathBuf::from("a/b/c/d.so".replace("c/d", "c")))
		);
		for name in [
			"",
			"/etc/passwd",
			"../x",
			"a/../b",
			"a//b",
			"C:\\x",
			"a\\b",
			"a/./b",
		] {
			assert_eq!(safe_path(name), None, "{name:?}");
		}
	}
}
