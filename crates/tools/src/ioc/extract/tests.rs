use super::*;

const TEXT: &str = "From 203.0.113.9 the host mail.evil-example.com served https://evil-example.com/login?next=/home, then http://93.184.215.14/payload.exe.\nSHA-256 4ec2d2ad14563fec16af62c6e1959fe7351b6559962d82c87de8eff5dee8d665 md5 d41d8cd98f00b204e9800998ecf8427e sha1 da39a3ee5e6b4b0d3255bfef95601890afd80709.\nCVE-2024-3094 and cve-2021-44228. Version 1.2.3.4.5, report.pdf, 10.0.0.5, 2001:db8::1 and [2606:2800::1]:443. Time 12:30:45. See (https://a.test/Foo_(bar)) and https://b.test/x).\nAgain 203.0.113.9, mail.evil-example.com and CVE-2024-3094.";

#[test]
fn the_indicators_of_a_text_come_out_once_each_with_their_notes() {
	let found = extract(TEXT);
	assert_eq!(
		found.ipv4,
		[
			("203.0.113.9".to_string(), "for documentation"),
			("93.184.215.14".to_string(), ""),
			("10.0.0.5".to_string(), "private"),
		]
	);
	assert_eq!(
		found.ipv6,
		[
			("2001:db8::1".to_string(), "for documentation"),
			("2606:2800::1".to_string(), "")
		]
	);
	// A URL's host is a domain once; an address in a URL is not a name.
	assert_eq!(
		found.domains,
		[
			"evil-example.com",
			"a.test",
			"b.test",
			"mail.evil-example.com"
		]
	);
	assert_eq!(
		found.urls,
		[
			"https://evil-example.com/login?next=/home",
			"http://93.184.215.14/payload.exe",
			"https://a.test/Foo_(bar)",
			"https://b.test/x"
		]
	);
	assert_eq!(found.md5, ["d41d8cd98f00b204e9800998ecf8427e"]);
	assert_eq!(found.sha1, ["da39a3ee5e6b4b0d3255bfef95601890afd80709"]);
	assert_eq!(
		found.sha256,
		["4ec2d2ad14563fec16af62c6e1959fe7351b6559962d82c87de8eff5dee8d665"]
	);
	assert_eq!(found.cve, ["CVE-2024-3094", "CVE-2021-44228"]);
	assert_eq!((found.count(), found.kinds()), (18, 8));

	let said = ioc_extract_exec(&IocExtractArgs {
		text: Some(TEXT.to_string()),
		file: None,
	})
	.unwrap();
	assert!(
		said.starts_with("ioc_extract: 18 indicator(s) in 8 kind(s) · from text of ")
			&& said.contains(" characters · read locally, nothing asked of the network\n"),
		"{said}"
	);
	assert!(
		said.contains(
			"ipv4 (3): 203.0.113.9 (for documentation), 93.184.215.14, 10.0.0.5 (private)\n"
		),
		"{said}"
	);
	assert!(
		said.contains("cve (2): CVE-2024-3094, CVE-2021-44228\n"),
		"{said}"
	);
	assert!(
		said.ends_with(
			"these are what the text names; ioc_check says what the sources publish of one\n"
		),
		"{said}"
	);

	// What is not an indicator stays out: a version, a file's name, a time, a MAC address.
	let quiet = extract("v1.2.3.4.5 report.pdf 12:30:45 00:1A:2B:3C:4D:5E 999.1.1.1");
	assert_eq!(quiet.count(), 0, "{quiet:?}");
	// A punycode name is a domain.
	assert_eq!(
		extract("see xn--bcher-kva.example.").domains,
		["xn--bcher-kva.example"]
	);
}

#[test]
fn text_or_file_says_what_is_wrong_with_the_call() {
	assert!(text_or_file(Some(" a "), Some("b.rs")).is_err());
	assert!(text_or_file(None, None).is_err());
	assert!(text_or_file(Some("  "), None).is_err());
	assert_eq!(
		text_or_file(Some(" hello "), None).unwrap(),
		("hello".to_string(), "text".to_string())
	);
	// A file of the workspace is read; one outside it, or missing, is refused.
	let (read, from) = text_or_file(None, Some("Cargo.toml")).unwrap();
	assert_eq!(from, "file Cargo.toml");
	assert!(read.starts_with("[package]"), "{}", &read[..40]);
	let outside = text_or_file(None, Some("/etc/hostname")).unwrap_err();
	assert!(
		outside.to_string().contains("outside the workspace"),
		"{outside}"
	);
	let missing = text_or_file(None, Some("no-such-file.txt")).unwrap_err();
	assert!(
		missing.to_string().contains("could not be read"),
		"{missing}"
	);
}

#[test]
fn an_indicator_is_known_by_its_shape() {
	assert_eq!(
		indicator_of(" cve-2024-3094 ").unwrap(),
		Indicator::Cve("CVE-2024-3094".to_string())
	);
	assert!(
		indicator_of("AS15169").is_err(),
		"an AS number is for rdap_lookup"
	);
	assert!(indicator_of("2606:2800::1").is_ok());
	assert!(indicator_of("d41d8cd98f00b204e9800998ecf8427e").is_ok());
	assert_eq!(
		indicator_of("Example.COM.").unwrap(),
		Indicator::Domain("example.com".to_string())
	);
	assert_eq!(hash_of("zz"), None);
}
