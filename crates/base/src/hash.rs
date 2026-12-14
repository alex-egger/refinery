//! SHA-256, the one hash the workspace needs: a file against the checksum its release
//! reports, a page by what it holds, and a public key by its fingerprint. It is done in Rust
//! ([`sha2`]), so that no hashing keeps a C library in the build.

pub use sha2::{Digest, Sha256};

/// The SHA-256 of `bytes`.
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
	Sha256::digest(bytes).into()
}

/// The SHA-256 of `bytes`, as sixty-four lowercase hexadecimal digits.
pub fn sha256_hex(bytes: &[u8]) -> String {
	sha256(bytes)
		.iter()
		.map(|byte| format!("{byte:02x}"))
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_digest_is_the_published_one() {
		// The two vectors every implementation is checked against.
		assert_eq!(
			sha256_hex(b""),
			"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
		);
		assert_eq!(
			sha256_hex(b"abc"),
			"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
		);
		assert_eq!(sha256(b"abc")[0], 0xba);
	}
}
