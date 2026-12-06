//! The keys a lookup can use, for this run. Every lookup works without its key and says which
//! source answered; a key adds one, or lifts a limit. A key is named in output, never printed.

use std::sync::{Arc, RwLock};

use crate::dotenv::{Env, Keys};

static KEYS: RwLock<Option<Arc<Keys>>> = RwLock::new(None);

/// Read the configuration, once. Before that, and in a run that was never configured, there are
/// none.
pub fn configure(env: &Env) {
	*KEYS.write().unwrap_or_else(|error| error.into_inner()) =
		Some(Arc::new(env.keys.clone()));
}

/// The keys of this run.
pub fn keys() -> Arc<Keys> {
	KEYS.read()
		.unwrap_or_else(|error| error.into_inner())
		.clone()
		.unwrap_or_default()
}

/// `text` with every key of this run that is in it taken out. A source that refuses a request
/// sometimes says the key back.
pub fn redacted(text: &str) -> String {
	keys().redact(text)
}

#[cfg(any(test, feature = "test-support"))]
pub fn set_for_tests(keys: Keys) {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	*KEYS.write().unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(keys));
}

#[cfg(any(test, feature = "test-support"))]
pub fn reset_for_tests() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	*KEYS.write().unwrap_or_else(|error| error.into_inner()) = None;
}

/// The one set of keys is shared by every test, so those that change it take turns.
#[cfg(any(test, feature = "test-support"))]
pub static TAKEN: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_key_that_came_back_in_an_answer_is_taken_out() {
		reset_for_tests();
		assert_eq!(
			redacted("key sk-abcdef0123456789 here"),
			"key sk-abcdef0123456789 here"
		);
		set_for_tests(serde_json::from_str(r#"{"brave":"BSAabcdef0123456789"}"#).unwrap());
		assert_eq!(
			redacted("Invalid key BSAabcdef0123456789 for this plan"),
			"Invalid key [key] for this plan"
		);
		assert_eq!(
			format!("{:?}", keys()),
			"Keys { set: [\"brave\"] }",
			"a key is named and never printed"
		);
		reset_for_tests();
		assert!(keys().named().is_empty());
	}
}
