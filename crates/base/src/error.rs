//! The one type a failure comes back as, from this crate up to the tools: its kind, the sentence
//! that says what happened, and the error underneath it when there was one.

use std::{borrow::Cow, io, sync::Arc};

use rig::tool::{ToolErrorKind, ToolExecutionError};

/// A failure behind a trait object: what an [`Error`] keeps underneath it. An error is put
/// behind it as itself, never in a box of its own: a boxed error in the box is a different type,
/// and nothing below can see what is in it.
pub type AnyError = Box<dyn std::error::Error + Send + Sync>;

/// A [`Result`] whose failure is an [`Error`]. An `E` is still written where a crate reports a
/// failure of its own type, as the tools do with [`ToolExecutionError`].
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// What went wrong, in the few terms a caller can act on.
///
/// Eight of these are the terms [`ToolExecutionError`] sorts a tool's failures by, under the same
/// names, so that a failure keeps its kind on its way to the model. [`Io`](ErrorKind::Io) and
/// [`Database`](ErrorKind::Database) name what a sentence would otherwise have to be read to
/// learn. [`Other`](ErrorKind::Other) is a failure that is only what it says, which most of what
/// the crates write as a sentence is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
	/// An argument, a file or an answer was malformed, or asked for something that makes no sense.
	InvalidArgs,
	/// What was asked for is not there: a file, a record, a name.
	NotFound,
	/// A policy, the system or a person refused it.
	PermissionDenied,
	/// It took longer than it was given.
	Timeout,
	/// It was stopped before it finished.
	Cancelled,
	/// The service asked for less, for now.
	RateLimited,
	/// The model provider, or a data source behind a tool, failed on its own side.
	Provider,
	/// A host could not be reached, or the connection did not hold.
	Network,
	/// The filesystem or the process would not do what was asked.
	Io,
	/// The store would not read or write.
	Database,
	/// A failure that is only its sentence.
	Other,
}

impl ErrorKind {
	/// The kind of a failure the operating system reported.
	pub fn of_io(reported: io::ErrorKind) -> Self {
		use io::ErrorKind as Reported;
		match reported {
			Reported::NotFound => Self::NotFound,
			Reported::PermissionDenied => Self::PermissionDenied,
			Reported::TimedOut => Self::Timeout,
			Reported::InvalidInput | Reported::InvalidData => Self::InvalidArgs,
			Reported::ConnectionRefused
			| Reported::ConnectionReset
			| Reported::ConnectionAborted
			| Reported::NotConnected
			| Reported::BrokenPipe
			| Reported::AddrNotAvailable
			| Reported::NetworkUnreachable
			| Reported::HostUnreachable
			| Reported::NetworkDown => Self::Network,
			_ => Self::Io,
		}
	}
}

impl From<ErrorKind> for ToolErrorKind {
	fn from(kind: ErrorKind) -> Self {
		match kind {
			ErrorKind::InvalidArgs => Self::InvalidArgs,
			ErrorKind::NotFound => Self::NotFound,
			ErrorKind::PermissionDenied => Self::PermissionDenied,
			ErrorKind::Timeout => Self::Timeout,
			ErrorKind::Cancelled => Self::Cancelled,
			ErrorKind::RateLimited => Self::RateLimited,
			ErrorKind::Provider => Self::Provider,
			ErrorKind::Network => Self::Network,
			ErrorKind::Io | ErrorKind::Database | ErrorKind::Other => Self::Other,
		}
	}
}

impl From<ToolErrorKind> for ErrorKind {
	fn from(kind: ToolErrorKind) -> Self {
		match kind {
			ToolErrorKind::InvalidArgs => Self::InvalidArgs,
			ToolErrorKind::NotFound => Self::NotFound,
			ToolErrorKind::PermissionDenied => Self::PermissionDenied,
			ToolErrorKind::Timeout => Self::Timeout,
			ToolErrorKind::Cancelled => Self::Cancelled,
			ToolErrorKind::RateLimited => Self::RateLimited,
			ToolErrorKind::Provider => Self::Provider,
			ToolErrorKind::Network => Self::Network,
			ToolErrorKind::Other => Self::Other,
		}
	}
}

/// A failure: its kind, the sentence that says what happened, and the error underneath it when
/// there was one.
///
/// The sentence stands on its own. It says what was being done and what came of it, which is
/// what a person reads in the terminal and what a tool hands the model, and it is all that
/// `Display` writes. The error underneath is kept for what a sentence cannot be asked: its kind,
/// and the type it is, which [`downcast_ref`](Error::downcast_ref) reaches.
///
/// Most failures are only a sentence: [`ErrorKind::Other`], from a `String`. One that wraps a
/// typed error keeps the error as its source and takes its kind from it, so that an unreadable
/// file is [`ErrorKind::NotFound`] and a request that ran out of time is [`ErrorKind::Timeout`]
/// without anyone reading the sentence.
///
/// ```
/// use refinery_base::error::Context;
/// use refinery_base::{Error, ErrorKind};
///
/// let missing = std::fs::read("/a/file/that/is/not/there")
///     .context("could not read the file")
///     .unwrap_err();
/// assert_eq!(missing.kind(), ErrorKind::NotFound);
/// assert!(missing.to_string().starts_with("could not read the file: "));
/// assert!(missing.downcast_ref::<std::io::Error>().is_some());
///
/// let refused = Error::new(ErrorKind::InvalidArgs, "the page count has to be above zero");
/// assert_eq!(refused.to_string(), "the page count has to be above zero");
/// ```
#[derive(Debug, Clone)]
pub struct Error {
	kind: ErrorKind,
	message: String,
	source: Option<Arc<dyn std::error::Error + Send + Sync>>,
}

impl Error {
	/// A failure that is only what it says.
	pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
		Self {
			kind,
			message: message.into(),
			source: None,
		}
	}

	/// A failure of `kind` that says `message`, caused by `source`. The message is written
	/// without the cause, since the cause's own words follow it.
	pub fn caused(
		kind: ErrorKind,
		message: impl std::fmt::Display,
		source: impl Into<AnyError>,
	) -> Self {
		let source = source.into();
		Self {
			kind,
			message: format!("{message}: {source}"),
			source: Some(Arc::from(source)),
		}
	}

	/// The same, with the kind read from the cause: an [`Error`] keeps the one it has, an
	/// [`io::Error`] says its kind, and anything else is [`ErrorKind::Other`]. To say the kind
	/// for a cause of another type, use [`caused`](Error::caused).
	pub fn context(message: impl std::fmt::Display, source: impl Into<AnyError>) -> Self {
		let source = source.into();
		let kind = kind_of(source.as_ref());
		Self {
			kind,
			message: format!("{message}: {source}"),
			source: Some(Arc::from(source)),
		}
	}

	/// The error underneath, kept as it is and saying only what it says itself. Its kind is
	/// read from it: an [`Error`] keeps its own, an [`io::Error`] says its kind, and anything
	/// else is [`ErrorKind::Other`].
	pub fn of<E: std::error::Error + Send + Sync + 'static>(source: E) -> Self {
		carried(kind_of(&source), source)
	}

	/// The same failure with the error underneath it, for a sentence that already says in full
	/// what came of it in its own words. A failure of [`ErrorKind::Other`] takes its kind from
	/// the error.
	pub fn under(mut self, source: impl Into<AnyError>) -> Self {
		let source = source.into();
		if self.kind == ErrorKind::Other {
			self.kind = kind_of(source.as_ref());
		}
		self.source = Some(Arc::from(source));
		self
	}

	pub fn kind(&self) -> ErrorKind {
		self.kind
	}

	/// Whether the failure is of this kind.
	pub fn is(&self, kind: ErrorKind) -> bool {
		self.kind == kind
	}

	/// The first error in the chain, this one included, that is an `E`.
	pub fn downcast_ref<E: std::error::Error + 'static>(&self) -> Option<&E> {
		let mut at: &(dyn std::error::Error + 'static) = self;
		loop {
			if let Some(found) = at.downcast_ref::<E>() {
				return Some(found);
			}
			at = at.source()?;
		}
	}

	/// The same failure with every secret in its sentence replaced, for wherever the sentence is
	/// shown or sent on. The cause goes with it: a secret is as likely to be in there.
	pub fn redacted(&self) -> Self {
		Self::new(self.kind, crate::keys::redacted(&self.message))
	}
}

/// The kind of a failure kept underneath another one.
fn kind_of(source: &(dyn std::error::Error + 'static)) -> ErrorKind {
	if let Some(error) = source.downcast_ref::<Error>() {
		error.kind
	} else if let Some(reported) = source.downcast_ref::<io::Error>() {
		ErrorKind::of_io(reported.kind())
	} else {
		ErrorKind::Other
	}
}

/// A failure kept for what it is, saying only what it says itself.
fn carried<E: std::error::Error + Send + Sync + 'static>(kind: ErrorKind, source: E) -> Error {
	let message = source.to_string();
	Error {
		kind,
		message,
		source: Some(Arc::new(source)),
	}
}

impl std::fmt::Display for Error {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(&self.message)
	}
}

impl std::error::Error for Error {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		self.source
			.as_deref()
			.map(|source| source as &(dyn std::error::Error + 'static))
	}
}

impl From<String> for Error {
	fn from(message: String) -> Self {
		Self::new(ErrorKind::Other, message)
	}
}

impl From<&str> for Error {
	fn from(message: &str) -> Self {
		Self::new(ErrorKind::Other, message)
	}
}

impl From<Cow<'static, str>> for Error {
	fn from(message: Cow<'static, str>) -> Self {
		Self::new(ErrorKind::Other, message)
	}
}

impl From<io::Error> for Error {
	fn from(source: io::Error) -> Self {
		let kind = ErrorKind::of_io(source.kind());
		carried(kind, source)
	}
}

impl From<std::fmt::Error> for Error {
	fn from(source: std::fmt::Error) -> Self {
		carried(ErrorKind::Other, source)
	}
}

impl From<serde_json::Error> for Error {
	fn from(source: serde_json::Error) -> Self {
		carried(
			match source.classify() {
				serde_json::error::Category::Io => ErrorKind::Io,
				_ => ErrorKind::InvalidArgs,
			},
			source,
		)
	}
}

impl From<toml::de::Error> for Error {
	fn from(source: toml::de::Error) -> Self {
		carried(ErrorKind::InvalidArgs, source)
	}
}

impl From<toml::ser::Error> for Error {
	fn from(source: toml::ser::Error) -> Self {
		carried(ErrorKind::Other, source)
	}
}

impl From<regex::Error> for Error {
	fn from(source: regex::Error) -> Self {
		carried(ErrorKind::InvalidArgs, source)
	}
}

impl From<ToolExecutionError> for Error {
	fn from(source: ToolExecutionError) -> Self {
		carried(source.kind().into(), source)
	}
}

/// An [`Error`] behind a trait object comes back as itself, not wrapped in itself again.
impl From<AnyError> for Error {
	fn from(source: AnyError) -> Self {
		match source.downcast::<Error>() {
			Ok(error) => *error,
			Err(source) => {
				let kind = kind_of(source.as_ref());
				let message = source.to_string();
				Error {
					kind,
					message,
					source: Some(Arc::from(source)),
				}
			}
		}
	}
}

/// A failure on its way to the model: the same kind under rig's name, the same sentence, and
/// the error itself kept underneath, for whoever asks the tool error for it. Its cause is
/// reached through it.
impl From<Error> for ToolExecutionError {
	fn from(error: Error) -> Self {
		ToolExecutionError::new(error.kind.into(), error.message.clone()).with_source(error)
	}
}

/// Saying what was being done when an error came back, and keeping the error.
///
/// `.context(..)?` replaces the `.map_err(|error| format!("..: {error}"))?` that used to turn the
/// error into a sentence and lose it. It is written for every `Result` whose error is an error
/// type, ours included, so nothing has to be implemented to use it.
///
/// ```
/// use refinery_base::error::Context;
///
/// let parsed: Result<u8, _> = "x".parse::<u8>().context("could not read the page count");
/// assert_eq!(parsed.unwrap_err().to_string(), "could not read the page count: invalid digit found in string");
/// ```
pub trait Context<T, E> {
	/// `self`, with the error under a sentence that says what was being done.
	fn context(self, message: impl std::fmt::Display) -> Result<T>;
	/// `self`, with the error kept as it is, saying what it says itself. For a `?` on an error
	/// of a type nothing converts, where nothing more is to be said about it.
	fn kept(self) -> Result<T>;
	/// `self`, with the error kept under a sentence that already says in full what came of it,
	/// and takes the error to say so: for wording that does not end in the error's own words.
	fn explained<D: std::fmt::Display>(self, message: impl FnOnce(&E) -> D) -> Result<T>;
}

impl<T, E: std::error::Error + Send + Sync + 'static> Context<T, E>
	for std::result::Result<T, E>
{
	fn context(self, message: impl std::fmt::Display) -> Result<T> {
		self.map_err(|source| Error::context(message, source))
	}

	fn kept(self) -> Result<T> {
		self.map_err(Error::of)
	}

	fn explained<D: std::fmt::Display>(self, message: impl FnOnce(&E) -> D) -> Result<T> {
		self.map_err(|source| Error::from(message(&source).to_string()).under(source))
	}
}

#[cfg(test)]
mod tests;
