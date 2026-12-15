use super::*;

use crate::keys::{TAKEN, reset_for_tests, set_for_tests};
use io::ErrorKind as Reported;

#[test]
fn a_sentence_is_only_itself() {
	let error = Error::new(
		ErrorKind::InvalidArgs,
		"the page count has to be above zero",
	);
	assert_eq!(error.kind, ErrorKind::InvalidArgs);
	assert_eq!(error.to_string(), "the page count has to be above zero");
	assert!(error.source.is_none());

	let from_text: Error = "said as a literal".into();
	assert_eq!(from_text.kind, ErrorKind::Other);
	assert_eq!(
		Error::from(String::from("said as a string")).to_string(),
		"said as a string"
	);
}

#[test]
fn the_operating_system_says_the_kind() {
	let said = [
		(Reported::NotFound, ErrorKind::NotFound),
		(Reported::PermissionDenied, ErrorKind::PermissionDenied),
		(Reported::TimedOut, ErrorKind::Timeout),
		(Reported::InvalidInput, ErrorKind::InvalidArgs),
		(Reported::ConnectionRefused, ErrorKind::Network),
		(Reported::HostUnreachable, ErrorKind::Network),
		(Reported::Other, ErrorKind::Io),
	];
	for (reported, kind) in said {
		assert_eq!(ErrorKind::of_io(reported), kind, "{reported:?}");
	}

	let unreadable = Error::from(io::Error::new(Reported::PermissionDenied, "no"));
	assert_eq!(unreadable.kind, ErrorKind::PermissionDenied);
	assert_eq!(unreadable.to_string(), "no");
}

#[test]
fn context_says_what_was_being_done_and_keeps_the_error() {
	let read = std::fs::read("/a/file/that/is/not/there").context("could not read the file");
	let error = read.unwrap_err();
	let cause = std::fs::read("/a/file/that/is/not/there").unwrap_err();
	assert_eq!(
		error.to_string(),
		format!("could not read the file: {cause}")
	);
	assert_eq!(error.kind, ErrorKind::NotFound);
	assert!(
		error
			.downcast_ref::<io::Error>()
			.is_some_and(|cause| cause.kind() == Reported::NotFound)
	);

	// A cause of a type nothing says the kind of is Other, and is still kept.
	let count: Result<u8, _> = "x".parse::<u8>().context("could not read the page count");
	let error = count.unwrap_err();
	assert_eq!(
		error.to_string(),
		"could not read the page count: invalid digit found in string"
	);
	assert_eq!(error.kind, ErrorKind::Other);
	assert!(error.downcast_ref::<std::num::ParseIntError>().is_some());

	// Kept without a sentence, an error says only what it says itself, and is still there.
	let kept = std::fs::read("/a/file/that/is/not/there")
		.kept()
		.unwrap_err();
	assert_eq!(kept.to_string(), cause.to_string());
	assert_eq!(kept.kind, ErrorKind::NotFound);
	assert!(kept.downcast_ref::<io::Error>().is_some());
	let own = Err::<(), _>(Error::new(ErrorKind::RateLimited, "less"))
		.kept()
		.unwrap_err();
	assert_eq!(own.to_string(), "less");
	assert_eq!(own.kind, ErrorKind::RateLimited);
}

#[test]
fn a_sentence_that_quotes_the_cause_in_its_own_words_keeps_it_underneath() {
	let read = std::fs::read("/a/file/that/is/not/here")
		.explained(|error| format!("nothing came of reading the file ({error})"));
	let error = read.unwrap_err();
	let cause = std::fs::read("/a/file/that/is/not/here").unwrap_err();
	assert_eq!(
		error.to_string(),
		format!("nothing came of reading the file ({cause})")
	);
	assert_eq!(error.kind, ErrorKind::NotFound);
	assert!(error.downcast_ref::<io::Error>().is_some());
}

#[test]
fn a_wrapped_failure_keeps_its_own_kind_and_is_found_below() {
	let inner = Error::new(ErrorKind::RateLimited, "the source asked for less");
	let outer = Error::context("could not read the feed", inner);
	assert_eq!(outer.kind, ErrorKind::RateLimited);
	assert_eq!(
		outer.to_string(),
		"could not read the feed: the source asked for less"
	);

	// The kind can be said for a cause of any type.
	let stored = Error::caused(
		ErrorKind::Database,
		"could not save the note",
		io::Error::other("disk I/O error"),
	);
	assert_eq!(stored.kind, ErrorKind::Database);
	assert_eq!(
		stored.to_string(),
		"could not save the note: disk I/O error"
	);

	// The first of the type in the chain is the one found: this error itself.
	assert!(
		outer
			.downcast_ref::<Error>()
			.is_some_and(|found| found.kind == ErrorKind::RateLimited)
	);
	let deepest = Error::context("a", Error::context("b", io::Error::other("c")));
	assert!(deepest.downcast_ref::<io::Error>().is_some());
	assert!(deepest.downcast_ref::<std::num::ParseIntError>().is_none());
}

#[test]
fn a_failure_behind_a_trait_object_is_not_wrapped_in_itself() {
	let error = Error::new(ErrorKind::NotFound, "no game named that");
	let boxed: AnyError = Box::new(error);
	assert_eq!(Error::from(boxed).to_string(), "no game named that");
	let boxed_again =
		|| Box::new(Error::new(ErrorKind::NotFound, "no game named that")) as AnyError;
	assert_eq!(Error::from(boxed_again()).kind, ErrorKind::NotFound);
	assert_eq!(
		Error::from(boxed_again())
			.downcast_ref::<Error>()
			.unwrap()
			.kind,
		ErrorKind::NotFound
	);

	// And one that is not ours keeps its type under it.
	let foreign: AnyError = Box::new(io::Error::new(Reported::TimedOut, "slow"));
	assert_eq!(Error::from(foreign).kind, ErrorKind::Timeout);
}

#[test]
fn on_the_way_to_the_model_the_kind_and_the_cause_are_kept() {
	let error = std::fs::read("/a/file/that/is/not/there")
		.context("could not read the file")
		.unwrap_err();
	let said = error.clone();
	let for_the_model: ToolExecutionError = error.into();
	assert_eq!(for_the_model.kind(), ToolErrorKind::NotFound);
	assert_eq!(for_the_model.to_string(), said.to_string());
	// What is kept is the error itself; its cause is reached through it.
	assert!(
		for_the_model
			.downcast_ref::<Error>()
			.is_some_and(|kept| kept.downcast_ref::<io::Error>().is_some())
	);
	assert_eq!(for_the_model.retryable(), Some(false));

	// And back: the kind survives the round trip.
	assert_eq!(Error::from(for_the_model).kind, ErrorKind::NotFound);

	// A kind the model's errors have no name for is Other there, and the sentence is unchanged.
	let stored = ToolExecutionError::from(Error::caused(
		ErrorKind::Database,
		"could not save the note",
		io::Error::other("full"),
	));
	assert_eq!(stored.kind(), ToolErrorKind::Other);
	assert_eq!(stored.to_string(), "could not save the note: full");
}

#[test]
fn the_terms_of_the_two_kinds_line_up() {
	let said = [
		(ErrorKind::InvalidArgs, ToolErrorKind::InvalidArgs),
		(ErrorKind::NotFound, ToolErrorKind::NotFound),
		(ErrorKind::PermissionDenied, ToolErrorKind::PermissionDenied),
		(ErrorKind::Timeout, ToolErrorKind::Timeout),
		(ErrorKind::Cancelled, ToolErrorKind::Cancelled),
		(ErrorKind::RateLimited, ToolErrorKind::RateLimited),
		(ErrorKind::Provider, ToolErrorKind::Provider),
		(ErrorKind::Network, ToolErrorKind::Network),
	];
	for (ours, theirs) in said {
		assert_eq!(ToolErrorKind::from(ours), theirs);
		assert_eq!(ErrorKind::from(theirs), ours);
	}
}

#[test]
fn what_came_from_a_typed_source_is_sorted_by_what_it_was() {
	// The pattern is read through a variable: clippy reads a literal one, and refuses it here.
	let unclosed = "(";
	let pattern: std::result::Result<(), regex::Error> =
		regex::Regex::new(unclosed).map(|_| ());
	assert_eq!(
		Error::from(pattern.unwrap_err()).kind,
		ErrorKind::InvalidArgs
	);

	let number: std::result::Result<u8, serde_json::Error> = serde_json::from_str("x");
	assert_eq!(
		Error::from(number.unwrap_err()).kind,
		ErrorKind::InvalidArgs
	);

	let document: std::result::Result<(), toml::de::Error> = toml::from_str("a = [");
	assert_eq!(
		Error::from(document.unwrap_err()).kind,
		ErrorKind::InvalidArgs
	);
}

#[test]
fn redaction_covers_the_sentence_and_lets_the_cause_go() {
	let _turn = TAKEN.lock().unwrap_or_else(|error| error.into_inner());
	reset_for_tests();
	set_for_tests(serde_json::from_str(r#"{"brave":"BSAabcdef0123456789"}"#).unwrap());
	let error = Error::context(
		"could not read the page",
		io::Error::other("the key BSAabcdef0123456789 was refused"),
	);
	let redacted = error.redacted();
	assert_eq!(
		redacted.to_string(),
		"could not read the page: the key [key] was refused"
	);
	assert_eq!(redacted.kind, error.kind);
	assert!(redacted.source.is_none());
	assert!(error.downcast_ref::<io::Error>().is_some());
	reset_for_tests();
}
