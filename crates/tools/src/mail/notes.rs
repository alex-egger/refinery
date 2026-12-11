//! What stands out from a mail's headers alone: a reply going to another domain, a name written
//! to pass for another, addresses that are not what they seem, and headers that are missing.

use std::sync::LazyLock;

use regex::Regex;

use super::{Addresses, Headers, domain_of};
use crate::osint::{cut, edits};

/// Every note the headers alone support, appended in the order they are reported. None of this
/// says a mail is genuine or forged; it says what the headers say.
pub(super) fn collect(headers: &Headers, addresses: &Addresses, notes: &mut Vec<String>) {
	let home = &addresses.home;

	// A reply or a bounce going somewhere other than the From's own domain.
	for (what, other) in [
		("Reply-To", &addresses.reply),
		("Return-Path", &addresses.envelope),
	] {
		let other_home = domain_of(other);
		if !other.is_empty() && !home.is_empty() && other_home != home {
			// One edit away is a name written to pass for the From's own.
			let alike =
				if other_home.len() >= 5 && home.len() >= 5 && edits(other_home, home) <= 1 {
					format!(", which looks like {home}")
				} else {
					String::new()
				};
			notes.push(format!(
				"the {what} is at another domain than the From: {other_home}, not {home}{alike}"
			));
		}
	}

	// A display name that is itself a name on the web, and not the one the address is at.
	static NAMED: LazyLock<Regex> = LazyLock::new(|| {
		refinery_base::shipped_pattern(r"^[a-z0-9-]+(?:\.[a-z0-9-]+)+$", "display name")
	});
	for display in [&addresses.shown, &addresses.reply_shown] {
		let named = display
			.split_whitespace()
			.map(|token| {
				token.trim_matches(|c: char| matches!(c, '<' | '>' | '"' | ',' | '@'))
			})
			.find(|token| {
				let named = token.to_ascii_lowercase();
				NAMED.is_match(&named) && named != *home
			});
		if let Some(named) = named {
			notes.push(format!(
				"a name in the display name, {named}, is not the domain the address is at, {home}"
			));
		}
	}

	// Characters that can pass for others they are not.
	for (what, value) in [
		("From", headers.first("from").unwrap_or("")),
		("Reply-To", headers.first("reply-to").unwrap_or("")),
	] {
		if value.contains("xn--") {
			notes.push(format!(
				"the {what} holds a domain written in punycode, which stands for characters of another \
				 script: {}",
				cut(value, 100)
			));
		} else if !value.is_ascii() {
			notes.push(format!(
				"the {what} holds characters outside ASCII, which can pass for others they are not: {}",
				cut(value, 100)
			));
		}
	}

	// A Message-ID written at a domain other than the From's own.
	if let Some(id) = headers.first("message-id")
		&& !home.is_empty()
		&& let Some((_, id_home)) = id.trim().trim_start_matches('<').rsplit_once('@')
		&& id_home.trim_end_matches('>').to_ascii_lowercase() != *home
	{
		notes.push(format!(
			"the Message-ID was written at another domain than the From: {}, not {home}",
			id_home.trim_end_matches('>')
		));
	}

	for wanted in ["date", "message-id"] {
		if headers.first(wanted).is_none() {
			notes.push(format!("no {wanted} header"));
		}
	}
}
