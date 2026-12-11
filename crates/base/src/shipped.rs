//! What refinery ships as a literal in its own source, and what to say when one of them is
//! wrong. A pattern that does not compile, or an invariant a table is built to hold, is a bug in
//! this build rather than anything the user did: the failure names what broke and says where to
//! take it.

use regex::Regex;

/// Where a bug in refinery itself is reported.
pub const BUGS: &str = "https://github.com/alex-egger/refinery/issues";

/// A regex refinery ships as a literal in its own source. One that does not compile is a bug in
/// this build, so it stops with [`invariant`] instead of unwrapping into a bare message.
#[track_caller]
pub fn shipped_pattern(source: &str, what: &str) -> Regex {
	match Regex::new(source) {
		Ok(pattern) => pattern,
		Err(error) => invariant(&format!("the {what} pattern does not compile: {error}")),
	}
}

/// Stop with what broke and what to do about it, for a failure that is a bug in this build of
/// refinery rather than anything the user did.
#[track_caller]
pub fn invariant(what: &str) -> ! {
	panic!(
		"{what}.\n\nThis is a bug in this build of refinery, not something you did. Run \
		 `refinery --version` and report it at {BUGS} with this message and what you were \
		 doing when it appeared."
	);
}
