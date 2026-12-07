//! `email_headers`: what a mail's headers state, read locally.
//!
//! A header is the sender's word until a receiver writes its own. This reads both as written:
//! who the mail says it is from, where a reply would go, the hops it passed through, and what a
//! receiver found when it checked them. It asks nothing of the network, and it does not say a
//! mail is genuine or forged.

use std::{net::IpAddr, sync::LazyLock};

use regex::Regex;
use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	dates,
	ioc::text_or_file,
	osint::{cut, edits, is_public},
};

/// How much of one header's value is shown.
const SHOWN: usize = 160;

#[derive(Debug, Clone, Deserialize)]
pub struct EmailHeadersArgs {
	/// The headers of a mail, from its first line. Give this or `file`.
	#[serde(default)]
	pub text: Option<String>,
	/// An `.eml` file, or any text file, in the workspace. Give this or `text`.
	#[serde(default)]
	pub file: Option<String>,
}

pub struct EmailHeaders;

impl Tool for EmailHeaders {
	const NAME: &'static str = "email_headers";
	type Error = ToolExecutionError;
	type Args = EmailHeadersArgs;
	type Output = String;

	fn description(&self) -> String {
		"Read a mail's headers: who it says it is from and where a reply would go, what the receiver wrote about SPF, DKIM and DMARC, the Received chain from the first hop to the last, and what stands out: a reply going to another domain, a name written to pass for another, addresses that are not what they seem. Read locally; nothing is asked of the network."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"text":{"type":"string","description":"The headers from the mail's first line; give this or file"},
			"file":{"type":"string","description":"An .eml file in the workspace; give this or text"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		email_headers_exec(&args)
	}
}

/// A mail's headers: each by its lower-case name and in order, with repeats kept and long
/// lines unfolded.
struct Headers(Vec<(String, String)>);

impl Headers {
	fn read(text: &str) -> Self {
		let mut out: Vec<(String, String)> = Vec::new();
		for line in text.lines() {
			if line.trim().is_empty() {
				break;
			}
			// The line an mbox file writes before a mail is not a header.
			if out.is_empty() && line.starts_with("From ") {
				continue;
			}
			if line.starts_with([' ', '\t']) {
				if let Some((_, value)) = out.last_mut() {
					value.push(' ');
					value.push_str(line.trim());
				}
				continue;
			}
			match line.split_once(':') {
				Some((name, value))
					if !name.is_empty() && !name.contains(char::is_whitespace) =>
				{
					out.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
				}
				_ => break,
			}
		}
		Self(out)
	}

	fn first(&self, name: &str) -> Option<&str> {
		self.all(name).first().copied()
	}

	/// The values of every header of that name, in any case it was written.
	fn all(&self, name: &str) -> Vec<&str> {
		self.0
			.iter()
			.filter(|(found, _)| *found == name.to_ascii_lowercase())
			.map(|(_, value)| value.as_str())
			.collect()
	}

	fn count(&self) -> usize {
		self.0.len()
	}
}

/// An address as a header writes it: the name shown before it, and the address itself.
fn split_address(value: &str) -> (String, String) {
	let unquote = |text: &str| text.trim().trim_matches('"').trim().to_string();
	match (value.find('<'), value.find('>')) {
		(Some(open), Some(close)) if open < close => (
			unquote(&value[..open]),
			value[open + 1..close].trim().to_string(),
		),
		_ => {
			let words: Vec<&str> = value.split_whitespace().collect();
			match words.iter().position(|word| word.contains('@')) {
				Some(at) => (
					unquote(&words[..at].join(" ")),
					words[at]
						.trim_matches(|c: char| matches!(c, ',' | ';'))
						.to_string(),
				),
				None => (unquote(value), String::new()),
			}
		}
	}
}

/// The domain an address is at, as the address spells it.
fn domain_of(address: &str) -> &str {
	address.rsplit_once('@').map_or("", |(_, domain)| domain)
}

/// One `Received` header: the server that passed the mail on, the address it came from, the
/// server that took it, how, and when.
#[derive(Debug, Default)]
struct Hop {
	from: String,
	address: String,
	by: String,
	with: String,
	date: String,
}

/// The words of a clause, with a parenthesized comment kept whole.
fn words(clause: &str) -> Vec<String> {
	let mut words = Vec::new();
	let mut word = String::new();
	let mut depth = 0usize;
	for c in clause.chars() {
		match c {
			'(' => {
				depth += 1;
				word.push(c);
			}
			')' => {
				depth = depth.saturating_sub(1);
				word.push(c);
			}
			c if c.is_whitespace() && depth == 0 => {
				if !word.is_empty() {
					words.push(std::mem::take(&mut word));
				}
			}
			c => word.push(c),
		}
	}
	if !word.is_empty() {
		words.push(word);
	}
	words
}

fn hop(value: &str) -> Hop {
	// The date follows the last semicolon.
	let (rest, date) = match value.rsplit_once(';') {
		Some((rest, date)) => (rest, dates::rfc822(date.trim()).unwrap_or_default()),
		None => (value, String::new()),
	};
	static BRACKET: LazyLock<Regex> =
		LazyLock::new(|| Regex::new(r"\[([0-9A-Fa-f:.]+)\]").unwrap());
	let mut hop = Hop {
		date,
		..Hop::default()
	};
	// A clause runs from its keyword to the next one.
	let mut clause = 0u8;
	for word in words(rest) {
		// The keyword itself is not a value.
		let keyword = match word.to_ascii_lowercase().as_str() {
			"from" => Some(1),
			"by" => Some(2),
			"with" => Some(3),
			"id" | "for" | "via" => Some(4),
			_ => None,
		};
		if let Some(found) = keyword {
			clause = found;
			continue;
		}
		if clause == 1 {
			if hop.from.is_empty() {
				hop.from = word.clone();
			}
			// The address is in the brackets after the sending server's name.
			if hop.address.is_empty()
				&& let Some(found) = BRACKET.captures(&word)
			{
				hop.address = found[1].to_string();
			}
		} else if clause == 2 && hop.by.is_empty() {
			hop.by = word.clone();
		} else if clause == 3 && hop.with.is_empty() {
			hop.with = word.clone();
		}
	}
	hop
}

/// What a receiver wrote about a mail's own authentication.
#[derive(Debug, Default)]
struct Authentication {
	spf: Option<String>,
	dkim: Option<String>,
	dmarc: Option<String>,
}

impl Authentication {
	fn read(headers: &Headers) -> Self {
		static RESULT: LazyLock<Regex> = LazyLock::new(|| {
			Regex::new(
				r"(?i)\b(spf|dkim|dmarc)\s*=\s*(pass|fail|softfail|neutral|none|temperror|permerror|policy)\b",
			)
			.unwrap()
		});
		let mut read = Self::default();
		// The first header is the receiver's own; the first word of each result is the one kept.
		for value in headers.all("authentication-results") {
			for found in RESULT.captures_iter(value) {
				let result = found[2].to_ascii_lowercase();
				match found[1].to_ascii_lowercase().as_str() {
					"spf" if read.spf.is_none() => read.spf = Some(result),
					"dkim" if read.dkim.is_none() => read.dkim = Some(result),
					"dmarc" if read.dmarc.is_none() => read.dmarc = Some(result),
					_ => {}
				}
			}
		}
		if read.spf.is_none()
			&& let Some(spf) = headers.first("received-spf")
		{
			read.spf = spf.split_whitespace().next().map(str::to_ascii_lowercase);
		}
		read
	}

	fn line(&self) -> String {
		let one = |name: &str, result: &Option<String>| match result {
			Some(result) => format!("{name} {result}"),
			None => format!("{name} not stated"),
		};
		format!(
			"authentication: {} · {} · {}",
			one("spf", &self.spf),
			one("dkim", &self.dkim),
			one("dmarc", &self.dmarc)
		)
	}
}

fn email_headers_exec(args: &EmailHeadersArgs) -> Result<String, ToolExecutionError> {
	let (text, from) = text_or_file(args.text.as_deref(), args.file.as_deref())?;
	let headers = Headers::read(&text);
	if headers.first("from").is_none() && headers.all("received").is_empty() {
		return Err(ToolExecutionError::other(
			"no mail headers in it: give the text from the top of the message, its headers first",
		));
	}
	let (shown, sender) = split_address(headers.first("from").unwrap_or(""));
	let home = domain_of(&sender).to_ascii_lowercase();
	let (reply_shown, reply) = split_address(headers.first("reply-to").unwrap_or(""));
	let envelope = split_address(headers.first("return-path").unwrap_or("")).1;
	let mut notes: Vec<String> = Vec::new();

	let mut out = format!(
		"email_headers: from {from} of {} characters · {} header(s) · read locally, nothing asked of the network\n",
		text.chars().count(),
		headers.count()
	);
	let mut line = |name: &str, value: &str| {
		if !value.is_empty() {
			out.push_str(&format!("{name}: {}\n", cut(value, SHOWN)));
		}
	};
	line(
		"from",
		&if shown.is_empty() {
			sender.clone()
		} else {
			format!("{shown:?} <{sender}>")
		},
	);
	line("reply-to", headers.first("reply-to").unwrap_or(""));
	line("sender", headers.first("sender").unwrap_or(""));
	line("return-path", headers.first("return-path").unwrap_or(""));
	line("to", headers.first("to").unwrap_or(""));
	line("subject", headers.first("subject").unwrap_or(""));
	line("date", headers.first("date").unwrap_or(""));
	line("message-id", headers.first("message-id").unwrap_or(""));

	// What a receiver says it found. With none of it, nothing has been checked in this copy.
	let authentication = Authentication::read(&headers);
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

	// The chain as the mail travelled: the last hop is written first.
	let hops: Vec<Hop> = headers
		.all("received")
		.iter()
		.rev()
		.map(|value| hop(value))
		.collect();
	if hops.is_empty() {
		out.push_str("received: no Received header, so no hop is stated\n");
	} else {
		out.push_str(&format!("received: {} hop(s), first to last\n", hops.len()));
		for (at, hop) in hops.iter().enumerate() {
			let address = if hop.address.is_empty() {
				String::new()
			} else {
				format!(" [{}]", hop.address)
			};
			out.push_str(&format!(
				"  {}. from {}{address} by {}{}{}\n",
				at + 1,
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
			));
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
	}

	// What stands out.
	for (what, other) in [("Reply-To", &reply), ("Return-Path", &envelope)] {
		let other_home = domain_of(other);
		if !other.is_empty() && !home.is_empty() && other_home != home {
			// One edit away is a name written to pass for the From's own.
			let alike =
				if other_home.len() >= 5 && home.len() >= 5 && edits(other_home, &home) <= 1 {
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
	static NAMED: LazyLock<Regex> =
		LazyLock::new(|| Regex::new(r"^[a-z0-9-]+(?:\.[a-z0-9-]+)+$").unwrap());
	for display in [&shown, &reply_shown] {
		let named = display
			.split_whitespace()
			.map(|token| {
				token.trim_matches(|c: char| matches!(c, '<' | '>' | '"' | ',' | '@'))
			})
			.find(|token| {
				let named = token.to_ascii_lowercase();
				NAMED.is_match(&named) && named != home
			});
		if let Some(named) = named {
			notes.push(format!(
				"a name in the display name, {named}, is not the domain the address is at, {home}"
			));
		}
	}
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
	if let Some(id) = headers.first("message-id")
		&& !home.is_empty()
		&& let Some((_, id_home)) = id.trim().trim_start_matches('<').rsplit_once('@')
		&& id_home.trim_end_matches('>').to_ascii_lowercase() != home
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
	if notes.is_empty() {
		out.push_str("nothing stands out from the headers alone\n");
	} else {
		out.push_str("what stands out:\n");
		for (at, note) in notes.iter().enumerate() {
			out.push_str(&format!("  {}. {note}\n", at + 1));
		}
	}
	out.push_str(
		"a header is the sender's word until a receiver writes its own: none of this says a mail is genuine or forged\n",
	);
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;

	const MAIL: &str = "Received: from mx.receiver.org (mx.receiver.org [192.0.2.10])\r\n\tby mail.receiver.org with ESMTPS id ABC123\r\n\tfor <alice@receiver.org>; Sat, 05 Dec 2026 11:00:02 +0000\r\nReceived: from mail-qa1.sender.example (mail-qa1.sender.example [198.51.100.7])\r\n\tby mx.receiver.org with ESMTP id XYZ789; Sat, 05 Dec 2026 11:00:01 +0000\r\nReceived: from smtp.evil.example (unknown [203.0.113.9])\r\n\tby mail-qa1.sender.example with ESMTPS; Sat, 05 Dec 2026 10:59:50 +0000\r\nAuthentication-Results: mx.receiver.org; spf=fail smtp.mailfrom=billing@xn--paypl-3ya.example; dkim=none; dmarc=fail\r\nDKIM-Signature: v=1; a=rsa-sha256; d=evil.example; s=sel1; h=from:to:subject; bh=abc; b=def\r\nFrom: \"PayPal\" <billing@xn--paypl-3ya.example>\r\nReply-To: support@paypa1.example\r\nReturn-Path: <bounce@mailer.evil.example>\r\nTo: alice@receiver.org\r\nSubject: Action required: verify your account\r\nDate: Sat, 5 Dec 2026 10:59:45 -0800\r\nMessage-ID: <abc123@mail.evil.example>\r\nX-Mailer: PHP\r\n\r\nThis is the body. It has a From: line in it.\r\nFrom: not-a-header@example.org\r\n";

	const CLEAN: &str = "From: Alice Example <alice@example.org>\nTo: bob@example.net\nSubject: Lunch\nDate: Fri, 04 Dec 2026 09:00:00 +0000\nMessage-ID: <lunch-1@example.org>\nReceived: from mail.example.org (mail.example.org [93.184.215.14])\n\tby mx.example.net with ESMTPS id 7; Fri, 04 Dec 2026 09:00:03 +0000\nAuthentication-Results: mx.example.net; spf=pass smtp.mailfrom=alice@example.org;\n\tdkim=pass header.d=example.org; dmarc=pass header.from=example.org\n";

	const PASSING_OFF: &str = "From: PayPal.com <billing@secure-billing.example>\nReply-To: <support@secure-billing.example>\nDate: Sat, 05 Dec 2026 10:59:45 -0800\nMessage-ID: <a@secure-billing.example>\nSubject: x\n";

	const ALIKE: &str = "From: PayPal <service@paypal.example>\nReply-To: support@paypa1.example\nDate: Sat, 05 Dec 2026 10:59:45 -0800\nMessage-ID: <a@paypal.example>\nSubject: x\n";

	fn args(text: &str) -> EmailHeadersArgs {
		EmailHeadersArgs {
			text: Some(text.to_string()),
			file: None,
		}
	}

	#[test]
	fn an_address_is_split_from_the_name_shown_before_it() {
		assert_eq!(
			split_address("\"PayPal\" <billing@example.net>"),
			("PayPal".to_string(), "billing@example.net".to_string())
		);
		assert_eq!(
			split_address("Alice Example alice@example.org"),
			("Alice Example".to_string(), "alice@example.org".to_string())
		);
		assert_eq!(
			split_address("alice@example.org"),
			(String::new(), "alice@example.org".to_string())
		);
		assert_eq!(
			split_address("no address"),
			("no address".to_string(), String::new())
		);
		assert_eq!(domain_of("a@B.Example.org"), "B.Example.org");
		assert_eq!(domain_of("no address"), "");
	}

	#[test]
	fn headers_are_unfolded_named_in_small_letters_and_kept_when_repeated() {
		let headers = Headers::read(MAIL);
		assert_eq!(headers.count(), 13, "the body's From: is not a header");
		assert_eq!(headers.all("received").len(), 3);
		assert!(
			headers.all("received")[0]
				.ends_with("for <alice@receiver.org>; Sat, 05 Dec 2026 11:00:02 +0000"),
			"{:?}",
			headers.all("received")[0]
		);
		assert_eq!(
			headers.first("X-MAILER").map(str::to_string),
			headers.first("x-mailer").map(str::to_string)
		);
		assert_eq!(
			headers.first("subject"),
			Some("Action required: verify your account")
		);
		// An mbox file's own first line is not a header either.
		let mbox = Headers::read(
			"From alice@example.org Sat Dec  5 11:00:03 2026\nSubject: x\n\nbody",
		);
		assert_eq!(mbox.count(), 1);
	}

	#[test]
	fn a_received_line_is_read_into_its_parts() {
		let read = hop(
			"from mail-qa1.sender.example (mail-qa1.sender.example [198.51.100.7])\n\tby mx.receiver.org with ESMTP id XYZ789 (Ubuntu); Sat, 05 Dec 2026 11:00:01 +0000",
		);
		assert_eq!(
			(
				read.from.as_str(),
				read.address.as_str(),
				read.by.as_str(),
				read.with.as_str()
			),
			(
				"mail-qa1.sender.example",
				"198.51.100.7",
				"mx.receiver.org",
				"ESMTP"
			)
		);
		assert_eq!(read.date, "2026-12-05T11:00:01Z");
		// The brackets in a comment of their own, and a date that is not one.
		let read = hop("by mx.example.net for <a@b.org>; not a date");
		assert_eq!(
			(read.from.as_str(), read.by.as_str()),
			("", "mx.example.net")
		);
		assert_eq!(read.date, "");
		let read = hop("from [2001:db8::1] by mx with ESMTP; Mon, 30 Nov 2026 23:59:59 -0500");
		assert_eq!(
			(read.from.as_str(), read.address.as_str()),
			("[2001:db8::1]", "2001:db8::1")
		);
		assert_eq!(read.date, "2026-12-01T04:59:59Z");
	}

	#[test]
	fn a_mail_is_read_as_its_headers_state_it() {
		let said = email_headers_exec(&args(MAIL)).unwrap();
		assert!(
			said.starts_with("email_headers: from text of ")
				&& said.contains(
					" characters · 13 header(s) · read locally, nothing asked of the network\n"
				),
			"{said}"
		);
		assert!(
			said.contains(
				"from: \"PayPal\" <billing@xn--paypl-3ya.example>\nreply-to: support@paypa1.example\nreturn-path: <bounce@mailer.evil.example>\nto: alice@receiver.org\nsubject: Action required: verify your account\ndate: Sat, 5 Dec 2026 10:59:45 -0800\nmessage-id: <abc123@mail.evil.example>\n"
			),
			"{said}"
		);
		assert!(
			said.contains("authentication: spf fail · dkim none · dmarc fail\n"),
			"{said}"
		);
		assert!(
			said.contains(
				"received: 3 hop(s), first to last\n  1. from smtp.evil.example [203.0.113.9] by mail-qa1.sender.example with ESMTPS · 2026-12-05T10:59:50Z\n  2. from mail-qa1.sender.example [198.51.100.7] by mx.receiver.org with ESMTP · 2026-12-05T11:00:01Z\n  3. from mx.receiver.org [192.0.2.10] by mail.receiver.org with ESMTPS · 2026-12-05T11:00:02Z\n"
			),
			"{said}"
		);
		assert!(
			said.contains(
				"what stands out:\n  1. the receiver's SPF check failed\n  2. the receiver's DMARC check failed\n  3. a hop names an address that is not on the public internet (203.0.113.9, 198.51.100.7, 192.0.2.10): a header can be written by anyone\n  4. the Reply-To is at another domain than the From: paypa1.example, not xn--paypl-3ya.example\n  5. the Return-Path is at another domain than the From: mailer.evil.example, not xn--paypl-3ya.example\n  6. the From holds a domain written in punycode, which stands for characters of another script: \"PayPal\" <billing@xn--paypl-3ya.example>\n  7. the Message-ID was written at another domain than the From: mail.evil.example, not xn--paypl-3ya.example\n"
			),
			"{said}"
		);
		assert!(
			said.ends_with(
				"a header is the sender's word until a receiver writes its own: none of this says a mail is genuine or forged\n"
			),
			"{said}"
		);
	}

	#[test]
	fn a_mail_with_nothing_out_of_place_says_so() {
		let said = email_headers_exec(&args(CLEAN)).unwrap();
		assert!(
			said.contains("authentication: spf pass · dkim pass · dmarc pass\n"),
			"{said}"
		);
		assert!(
			said.contains("received: 1 hop(s), first to last\n  1. from mail.example.org [93.184.215.14] by mx.example.net with ESMTPS · 2026-12-04T09:00:03Z\n"),
			"{said}"
		);
		assert!(
			said.contains("nothing stands out from the headers alone\n"),
			"{said}"
		);
		// A display name that is another's domain, with the reply kept at the address's own.
		let said = email_headers_exec(&args(PASSING_OFF)).unwrap();
		assert!(
			said.contains(
				"what stands out:\n  1. a name in the display name, PayPal.com, is not the domain the address is at, secure-billing.example\na header is the sender's word"
			),
			"{said}"
		);
		// A reply one edit away from the From's own domain.
		let said = email_headers_exec(&args(ALIKE)).unwrap();
		assert!(
			said.contains(
				"what stands out:\n  1. the Reply-To is at another domain than the From: paypa1.example, not paypal.example, which looks like paypal.example\na header is the sender's word"
			),
			"{said}"
		);
		// A copy with nothing from a receiver says that it has nothing.
		assert!(
			said.contains(
				"authentication: no Authentication-Results or Received-SPF header, so no receiver states whether SPF, DKIM or DMARC passed\n"
			),
			"{said}"
		);
		assert!(
			said.contains("received: no Received header, so no hop is stated\n"),
			"{said}"
		);
	}

	#[test]
	fn what_is_not_a_mail_says_so() {
		let said = email_headers_exec(&args("Subject: only a subject\n\nbody"))
			.unwrap_err()
			.to_string();
		assert!(said.contains("no mail headers in it"), "{said}");
		let said = email_headers_exec(&EmailHeadersArgs {
			text: None,
			file: None,
		})
		.unwrap_err()
		.to_string();
		assert!(said.contains("give `text` or `file`"), "{said}");
	}
}
