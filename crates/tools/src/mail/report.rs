//! The sections of an `email_headers` report: the addresses as written, what a receiver said
//! about authentication, the Received chain, and the notes that came out of all three.

use std::net::IpAddr;

use super::{Addresses, Authentication, Headers, Hop, SHOWN, hop};
use crate::osint::{cut, is_public};

/// The addressing headers as the mail writes them, each cut to what is shown, and only those
/// that have a value at all.
pub(super) fn addresses(headers: &Headers, addresses: &Addresses) -> String {
	let mut out = String::new();
	let mut line = |name: &str, value: &str| {
		if !value.is_empty() {
			out.push_str(&format!("{name}: {}\n", cut(value, SHOWN)));
		}
	};
	line(
		"from",
		&if addresses.shown.is_empty() {
			addresses.sender.clone()
		} else {
			format!("{:?} <{}>", addresses.shown, addresses.sender)
		},
	);
	line("reply-to", headers.first("reply-to").unwrap_or(""));
	line("sender", headers.first("sender").unwrap_or(""));
	line("return-path", headers.first("return-path").unwrap_or(""));
	line("to", headers.first("to").unwrap_or(""));
	line("subject", headers.first("subject").unwrap_or(""));
	line("date", headers.first("date").unwrap_or(""));
	line("message-id", headers.first("message-id").unwrap_or(""));
	out
}

/// What a receiver wrote about the mail's own authentication. With none of it, nothing has been
/// checked in this copy. Each `fail` a receiver states is noted.
pub(super) fn authentication(headers: &Headers, notes: &mut Vec<String>) -> String {
	let mut out = String::new();
	let authentication = Authentication::read(headers);
	if authentication.spf.is_none()
		&& authentication.dkim.is_none()
		&& authentication.dmarc.is_none()
	{
		out.push_str(
			"authentication: no Authentication-Results or Received-SPF header, so no receiver states whether SPF, DKIM or DMARC passed\n",
		);
	} else {
		out.push_str(&authentication.line());
		out.push('\n');
		for (name, result) in [
			("SPF", &authentication.spf),
			("DKIM", &authentication.dkim),
			("DMARC", &authentication.dmarc),
		] {
			if result.as_deref() == Some("fail") {
				notes.push(format!("the receiver's {name} check failed"));
			}
		}
	}
	if headers.first("dkim-signature").is_some() {
		out.push_str(
			"a DKIM-Signature header is present: a signature, which says nothing until a receiver says it verified\n",
		);
	}
	out
}

/// The chain as the mail travelled, last hop written first. A hop naming an address that is not
/// on the public internet was written, not routed, and is noted.
pub(super) fn received(headers: &Headers, notes: &mut Vec<String>) -> String {
	let mut out = String::new();
	let hops: Vec<Hop> = headers
		.all("received")
		.iter()
		.rev()
		.map(|value| hop(value))
		.collect();
	if hops.is_empty() {
		out.push_str("received: no Received header, so no hop is stated\n");
		return out;
	}
	out.push_str(&format!("received: {} hop(s), first to last\n", hops.len()));
	for (at, hop) in hops.iter().enumerate() {
		out.push_str(&hop_line(at + 1, hop));
	}
	// An address a hop names that is not on the public internet was written, not routed.
	let off: Vec<String> = hops
		.iter()
		.filter_map(|hop| hop.address.parse::<IpAddr>().ok())
		.filter(|ip| !is_public(*ip))
		.map(|ip| ip.to_string())
		.collect();
	if !off.is_empty() {
		notes.push(format!(
			"a hop names an address that is not on the public internet ({}): a header can be written by anyone",
			off.join(", ")
		));
	}
	out
}

/// One hop, numbered: where it came from, where it went, how, and when.
fn hop_line(at: usize, hop: &Hop) -> String {
	let address = if hop.address.is_empty() {
		String::new()
	} else {
		format!(" [{}]", hop.address)
	};
	format!(
		"  {at}. from {}{address} by {}{}{}\n",
		if hop.from.is_empty() {
			"(not stated)"
		} else {
			&hop.from
		},
		if hop.by.is_empty() {
			"(not stated)"
		} else {
			&hop.by
		},
		if hop.with.is_empty() {
			String::new()
		} else {
			format!(" with {}", hop.with)
		},
		if hop.date.is_empty() {
			String::new()
		} else {
			format!(" · {}", hop.date)
		}
	)
}

/// The notes, numbered, or the line that says there are none.
pub(super) fn standing_out(notes: &[String]) -> String {
	let mut out = String::new();
	if notes.is_empty() {
		out.push_str("nothing stands out from the headers alone\n");
	} else {
		out.push_str("what stands out:\n");
		for (at, note) in notes.iter().enumerate() {
			out.push_str(&format!("  {}. {note}\n", at + 1));
		}
	}
	out
}
