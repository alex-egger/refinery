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

/// The caller holds [`TAKEN`], from before it sets the keys until after it has read them.
#[cfg(any(test, feature = "test-support"))]
pub fn set_for_tests(keys: Keys) {
	*KEYS.write().unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(keys));
}

/// The caller holds [`TAKEN`].
#[cfg(any(test, feature = "test-support"))]
pub fn reset_for_tests() {
	*KEYS.write().unwrap_or_else(|error| error.into_inner()) = None;
}

/// The one set of keys is shared by every test, so those that change it take turns. A test
/// holds this from before it sets the keys until after it has read them: two writes that each
/// held it alone let one test's reset land between another's set and its first read.
#[cfg(any(test, feature = "test-support"))]
pub static TAKEN: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests;
