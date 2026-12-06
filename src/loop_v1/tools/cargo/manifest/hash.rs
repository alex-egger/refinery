//! Pure-Rust streaming SHA-256 (FIPS 180-4) and the file/workspace-tree hashing helpers
//! behind content fingerprints.

use std::{
	fs::{self, File},
	io::{Read, Seek, SeekFrom},
	path::Path,
	time::UNIX_EPOCH,
};

use crate::loop_v1::tools::workspace::IGNORED_DIRS;

const MAX_HASHED_FILE_BYTES: u64 = 32 * 1024 * 1024;
const LARGE_FILE_SAMPLE_BYTES: usize = 64 * 1024;

// ── Pure-Rust Streaming SHA-256 (FIPS 180-4) ─────────────────────────────────

const SHA256_INIT: [u32; 8] = [
	0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
	0x5be0cd19,
];

const SHA256_K: [u32; 64] = [
	0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
	0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
	0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
	0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
	0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
	0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
	0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
	0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
	0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
	0xc67178f2,
];

#[derive(Clone)]
pub(crate) struct Sha256 {
	state: [u32; 8],
	buf: [u8; 64],
	buf_len: usize,
	total_bytes: u64,
}

impl Default for Sha256 {
	fn default() -> Self {
		Self::new()
	}
}

impl Sha256 {
	pub(crate) fn new() -> Self {
		Self {
			state: SHA256_INIT,
			buf: [0u8; 64],
			buf_len: 0,
			total_bytes: 0,
		}
	}

	pub(crate) fn update(&mut self, mut data: &[u8]) {
		self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
		if self.buf_len > 0 {
			let needed = 64 - self.buf_len;
			if data.len() < needed {
				self.buf[self.buf_len..self.buf_len + data.len()].copy_from_slice(data);
				self.buf_len += data.len();
				return;
			}
			self.buf[self.buf_len..64].copy_from_slice(&data[..needed]);
			let block = self.buf;
			self.compress_block(&block);
			self.buf_len = 0;
			data = &data[needed..];
		}

		while data.len() >= 64 {
			let mut block = [0u8; 64];
			block.copy_from_slice(&data[..64]);
			self.compress_block(&block);
			data = &data[64..];
		}

		if !data.is_empty() {
			self.buf[..data.len()].copy_from_slice(data);
			self.buf_len = data.len();
		}
	}

	pub(crate) fn update_field(&mut self, bytes: &[u8]) {
		self.update(&(bytes.len() as u64).to_le_bytes());
		self.update(bytes);
	}

	pub(crate) fn finalize_hex(mut self) -> String {
		let bit_len = self.total_bytes.wrapping_mul(8);
		self.buf[self.buf_len] = 0x80;
		self.buf_len += 1;

		if self.buf_len > 56 {
			self.buf[self.buf_len..64].fill(0);
			let block = self.buf;
			self.compress_block(&block);
			self.buf_len = 0;
		}

		self.buf[self.buf_len..56].fill(0);
		self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
		let final_block = self.buf;
		self.compress_block(&final_block);

		const HEX: &[u8; 16] = b"0123456789abcdef";
		let mut out = String::with_capacity(64);
		for word in self.state {
			for b in word.to_be_bytes() {
				out.push(HEX[(b >> 4) as usize] as char);
				out.push(HEX[(b & 0x0f) as usize] as char);
			}
		}
		out
	}

	fn compress_block(&mut self, block: &[u8; 64]) {
		let mut w = [0u32; 64];
		for (i, chunk) in block.as_chunks::<4>().0.iter().enumerate() {
			w[i] = u32::from_be_bytes(*chunk);
		}
		for i in 16..64 {
			let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
			let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
			w[i] = w[i - 16]
				.wrapping_add(s0)
				.wrapping_add(w[i - 7])
				.wrapping_add(s1);
		}

		let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
		for i in 0..64 {
			let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
			let ch = (e & f) ^ ((!e) & g);
			let temp1 = h
				.wrapping_add(s1)
				.wrapping_add(ch)
				.wrapping_add(SHA256_K[i])
				.wrapping_add(w[i]);
			let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
			let maj = (a & b) ^ (a & c) ^ (b & c);
			let temp2 = s0.wrapping_add(maj);

			h = g;
			g = f;
			f = e;
			e = d.wrapping_add(temp1);
			d = c;
			c = b;
			b = a;
			a = temp1.wrapping_add(temp2);
		}

		self.state[0] = self.state[0].wrapping_add(a);
		self.state[1] = self.state[1].wrapping_add(b);
		self.state[2] = self.state[2].wrapping_add(c);
		self.state[3] = self.state[3].wrapping_add(d);
		self.state[4] = self.state[4].wrapping_add(e);
		self.state[5] = self.state[5].wrapping_add(f);
		self.state[6] = self.state[6].wrapping_add(g);
		self.state[7] = self.state[7].wrapping_add(h);
	}
}

pub(super) fn hash_file_state(hasher: &mut Sha256, path: &Path) {
	let Ok(meta) = fs::symlink_metadata(path) else {
		hasher.update_field(b"missing");
		return;
	};
	let ft = meta.file_type();
	if ft.is_symlink() {
		hasher.update_field(b"symlink");
		match fs::read_link(path) {
			Ok(target) => hasher.update_field(target.to_string_lossy().as_bytes()),
			Err(_) => hasher.update_field(b"unreadable_link"),
		}
		return;
	}
	if !ft.is_file() {
		hasher.update_field(b"non_regular");
		return;
	}

	let len = meta.len();
	hasher.update_field(b"file");
	hasher.update(&len.to_le_bytes());

	let Ok(mut file) = File::open(path) else {
		hasher.update_field(b"unreadable_file");
		return;
	};

	if len <= MAX_HASHED_FILE_BYTES {
		let mut file_hasher = Sha256::new();
		let mut buf = [0u8; 64 * 1024];
		loop {
			match file.read(&mut buf) {
				Ok(0) => break,
				Ok(n) => file_hasher.update(&buf[..n]),
				Err(_) => {
					hasher.update_field(b"read_err");
					return;
				}
			}
		}
		let hex = file_hasher.finalize_hex();
		hasher.update_field(hex.as_bytes());
	} else {
		let mtime_ns = meta
			.modified()
			.ok()
			.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
			.map(|d| d.as_nanos() as u64)
			.unwrap_or(0);
		hasher.update(&mtime_ns.to_le_bytes());
		let mut sample = vec![0u8; LARGE_FILE_SAMPLE_BYTES];
		if let Ok(n) = file.read(&mut sample) {
			hasher.update_field(&sample[..n]);
		}
		if file
			.seek(SeekFrom::End(-(LARGE_FILE_SAMPLE_BYTES as i64)))
			.is_ok()
			&& let Ok(n) = file.read(&mut sample)
		{
			hasher.update_field(&sample[..n]);
		}
	}
}

pub(super) fn hash_workspace_tree_recursive(root: &Path, current: &Path, hasher: &mut Sha256) {
	let Ok(read_dir) = fs::read_dir(current) else {
		return;
	};
	let mut entries: Vec<_> = read_dir.flatten().collect();
	entries.sort_by_key(|e| e.file_name());

	for entry in entries {
		let fname = entry.file_name();
		let fname_str = fname.to_string_lossy();
		if fname_str.contains(".loop-tmp-") || fname_str.starts_with(".verify_cache.json.tmp-")
		{
			continue;
		}
		let path = entry.path();
		let Ok(rel_raw) = path.strip_prefix(root) else {
			continue;
		};
		let rel = rel_raw.to_string_lossy().replace('\\', "/");
		let Ok(meta) = fs::symlink_metadata(&path) else {
			continue;
		};
		let ft = meta.file_type();
		if ft.is_dir() {
			if IGNORED_DIRS.contains(&fname_str.as_ref()) {
				continue;
			}
			hasher.update_field(b"dir");
			hasher.update_field(rel.as_bytes());
			hash_workspace_tree_recursive(root, &path, hasher);
		} else {
			hasher.update_field(b"entry");
			hasher.update_field(rel.as_bytes());
			hash_file_state(hasher, &path);
		}
	}
}

pub(super) fn hash_ancestor_cargo_configs(
	canonical_root: &Path,
	stop_at: Option<&Path>,
	hasher: &mut Sha256,
) {
	const ANCESTOR_BUILD_FILES: &[&str] = &[
		"Cargo.toml",
		"Cargo.lock",
		"rust-toolchain",
		"rust-toolchain.toml",
		".cargo/config.toml",
		".cargo/config",
	];
	for (depth, ancestor) in canonical_root.ancestors().skip(1).enumerate() {
		for rel in ANCESTOR_BUILD_FILES {
			let candidate = ancestor.join(rel);
			if candidate.exists() {
				hasher.update_field(b"ancestor_cfg");
				hasher.update(&(depth as u64).to_le_bytes());
				hasher.update_field(rel.as_bytes());
				hash_file_state(hasher, &candidate);
			}
		}
		if stop_at.is_some_and(|stop| ancestor == stop) {
			break;
		}
	}
}
