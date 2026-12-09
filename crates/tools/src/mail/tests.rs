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
	let mbox =
		Headers::read("From alice@example.org Sat Dec  5 11:00:03 2026\nSubject: x\n\nbody");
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
