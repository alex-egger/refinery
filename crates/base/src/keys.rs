//! The keys a lookup can use, for this run. Every lookup works without its key and says which
//! source answered; a key adds one, or lifts a limit. A key is named in output, never printed.

use std::{
	env,
	sync::{Arc, RwLock},
};

use crate::dotenv::{Env, Keys};

static KEYS: RwLock<Option<Arc<Keys>>> = RwLock::new(None);

/// The provider's own key of this run, kept beside [`KEYS`] so the two are read together. It is
/// a value like any lookup key's: a child process must not inherit it, and a source that says
/// it back must not show it.
static PROVIDER_KEY: RwLock<Option<Arc<String>>> = RwLock::new(None);

/// A key shorter than this is treated as no key at all, here and in [`Keys::redact`]: a few
/// characters could be anything, and matching by one would drop half a shell's variables.
pub(crate) const MIN_KEY_LEN: usize = 8;

/// Read the configuration, once. Before that, and in a run that was never configured, there are
/// none.
pub fn configure(env: &Env) {
	*KEYS.write().unwrap_or_else(|error| error.into_inner()) =
		Some(Arc::new(env.keys.clone()));
	// The model on this machine runs with the word `local` in the key's place; that is not a
	// secret, and it must not match half a shell's variables by value.
	let key = env.api_key.trim().to_string();
	*PROVIDER_KEY
		.write()
		.unwrap_or_else(|error| error.into_inner()) =
		(key.len() >= MIN_KEY_LEN).then(|| Arc::new(key));
}

/// The keys of this run.
pub fn keys() -> Arc<Keys> {
	KEYS.read()
		.unwrap_or_else(|error| error.into_inner())
		.clone()
		.unwrap_or_default()
}

/// Every secret value of this run: the lookup keys, and the provider's key. The values a child
/// process's environment is read against before it inherits anything.
pub fn secret_values() -> Vec<String> {
	let mut out = keys()
		.values()
		.into_iter()
		.filter(|key| key.len() >= MIN_KEY_LEN)
		.map(str::to_string)
		.collect::<Vec<_>>();
	if let Some(key) = PROVIDER_KEY
		.read()
		.unwrap_or_else(|error| error.into_inner())
		.as_ref()
	{
		out.push(key.to_string());
	}
	out
}

/// The key variables a child process never inherits, by name: this harness's own, and the
/// usual provider ones. A key exported under any other name is taken out by its value instead,
/// so the names here are the names a provider's key is called, not the only name it must be
/// caught under.
const KEY_ENV_NAMES: [&str; 5] = [
	"REFINERY_API_KEY",
	"OPENAI_API_KEY",
	"ANTHROPIC_API_KEY",
	"GEMINI_API_KEY",
	"GOOGLE_API_KEY",
];

/// Whether a variable of this run's environment may reach a child process: its name is none of
/// the key variables, and its value is none of this run's keys (`secrets`, from
/// [`secret_values`]). Every child the tools start is a stranger, and `git clone && refinery`
/// must not hand it the provider's key.
pub fn child_env_keeps(secrets: &[String], name: &str, value: &str) -> bool {
	!KEY_ENV_NAMES.contains(&name) && !secrets.iter().any(|secret| secret == value)
}

/// The environment a child process may inherit, as `(name, value)` pairs: every variable of
/// this run's environment that [`child_env_keeps`] keeps. A caller that starts a child clears
/// the command's environment, puts these back, and then sets only what it means to set.
pub fn child_environment() -> Vec<(String, String)> {
	child_environment_of(env::vars_os(), &secret_values())
}

/// [`child_environment`] over a given environment, which is the whole of it: the tests hand one
/// in, so they run the function a child's environment is made by and not a copy of it.
pub(crate) fn child_environment_of(
	variables: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
	secrets: &[String],
) -> Vec<(String, String)> {
	variables
		.into_iter()
		.filter_map(
			|(name, value)| match (name.into_string(), value.into_string()) {
				// A variable that cannot be read as text stays out: what is in it is not worth
				// risking for a child that would not read it whole anyway.
				(Ok(name), Ok(value)) => {
					child_env_keeps(secrets, &name, &value).then_some((name, value))
				}
				_ => None,
			},
		)
		.collect()
}

/// `text` with every key of this run that is in it taken out: the lookup keys of this run, and
/// the provider's key, one set for what the session keeps. A source that refuses a request
/// sometimes says the key back, so a key is taken out wherever it was said — in a tool's
/// answer as in a call's arguments.
pub fn redacted(text: &str) -> String {
	let mut out = keys().redact(text);
	// The provider's key stands beside the lookup keys and is taken out the same way; it never
	// reaches a lookup, but it comes back in what a shell said or a refusal echoed.
	let provider = PROVIDER_KEY
		.read()
		.unwrap_or_else(|error| error.into_inner())
		.clone();
	if let Some(key) = provider.as_deref().filter(|key| key.len() >= MIN_KEY_LEN) {
		out = out.replace(key, "[key]");
	}
	out
}

/// The caller holds [`TAKEN`], from before it sets the keys until after it has read them. The
/// stand-in run has no provider's key; [`set_provider_key_for_tests`] gives it one.
#[cfg(any(test, feature = "test-support"))]
pub fn set_for_tests(keys: Keys) {
	*KEYS.write().unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(keys));
	*PROVIDER_KEY
		.write()
		.unwrap_or_else(|error| error.into_inner()) = None;
}

/// The caller holds [`TAKEN`]. The provider's key of the stand-in run; a key too short to hide
/// is treated as none, as [`configure`] treats one.
#[cfg(any(test, feature = "test-support"))]
pub fn set_provider_key_for_tests(key: &str) {
	let key = key.trim().to_string();
	*PROVIDER_KEY
		.write()
		.unwrap_or_else(|error| error.into_inner()) =
		(key.len() >= MIN_KEY_LEN).then(|| Arc::new(key));
}

/// The caller holds [`TAKEN`].
#[cfg(any(test, feature = "test-support"))]
pub fn reset_for_tests() {
	*KEYS.write().unwrap_or_else(|error| error.into_inner()) = None;
	*PROVIDER_KEY
		.write()
		.unwrap_or_else(|error| error.into_inner()) = None;
}

/// The one set of keys is shared by every test, so those that change it take turns. A test
/// holds this from before it sets the keys until after it has read them: two writes that each
/// held it alone let one test's reset land between another's set and its first read.
#[cfg(any(test, feature = "test-support"))]
pub static TAKEN: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests;
