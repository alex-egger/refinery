//! `email_headers`: what a mail's headers state, read locally.
//!
//! A header is the sender's word until a receiver writes its own. This reads both as written:
//! who the mail says it is from, where a reply would go, the hops it passed through, and what a
//! receiver found when it checked them. It asks nothing of the network, and it does not say a
//! mail is genuine or forged.
//!
//! Submodules:
//! - [`report`]: the sections of the report: the addresses, the authentication, the hops.
//! - [`notes`]: what stands out from the headers alone.

use refinery_base::tool_impl;
use std::sync::LazyLock;

use regex::Regex;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::json;

use super::{dates, ioc::text_or_file};

mod notes;
mod report;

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

tool_impl! {
	EmailHeaders {
		name: "email_headers",
		args: EmailHeadersArgs,
		description: "Read a mail's headers: who it says it is from and where a reply would go, what the receiver wrote about SPF, DKIM and DMARC, the Received chain from the first hop to the last, and what stands out: a reply going to another domain, a name written to pass for another, addresses that are not what they seem. Read locally; nothing is asked of the network.",
		parameters: json!({"type":"object","properties":{
					"text":{"type":"string","description":"The headers from the mail's first line; give this or file"},
					"file":{"type":"string","description":"An .eml file in the workspace; give this or text"}
					}}),
		call: args => email_headers_exec(&args),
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

/// The addresses a mail writes, split into the parts the report and the notes both name.
struct Addresses {
	/// The display name in `From`, empty when the header has none.
	shown: String,
	/// The address in `From`.
	sender: String,
	/// The `From` domain, lower-cased, as the notes compare it.
	home: String,
	/// The display name in `Reply-To`.
	reply_shown: String,
	/// The address in `Reply-To`.
	reply: String,
	/// The address in `Return-Path`.
	envelope: String,
}

impl Addresses {
	fn read(headers: &Headers) -> Self {
		let (shown, sender) = split_address(headers.first("from").unwrap_or(""));
		let (reply_shown, reply) = split_address(headers.first("reply-to").unwrap_or(""));
		Self {
			home: domain_of(&sender).to_ascii_lowercase(),
			shown,
			sender,
			reply_shown,
			reply,
			envelope: split_address(headers.first("return-path").unwrap_or("")).1,
		}
	}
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
	static BRACKET: LazyLock<Regex> = LazyLock::new(|| {
		refinery_base::shipped_pattern(r"\[([0-9A-Fa-f:.]+)\]", "received header address")
	});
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
			refinery_base::shipped_pattern(
				r"(?i)\b(spf|dkim|dmarc)\s*=\s*(pass|fail|softfail|neutral|none|temperror|permerror|policy)\b",
				"authentication result",
			)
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
	let addresses = Addresses::read(&headers);
	let mut notes: Vec<String> = Vec::new();

	let mut out = format!(
		"email_headers: from {from} of {} characters · {} header(s) · read locally, nothing asked of the network\n",
		text.chars().count(),
		headers.count()
	);
	out.push_str(&report::addresses(&headers, &addresses));
	out.push_str(&report::authentication(&headers, &mut notes));
	out.push_str(&report::received(&headers, &mut notes));
	notes::collect(&headers, &addresses, &mut notes);
	out.push_str(&report::standing_out(&notes));
	out.push_str(
		"a header is the sender's word until a receiver writes its own: none of this says a mail is genuine or forged\n",
	);
	Ok(out)
}

#[cfg(test)]
mod tests;
