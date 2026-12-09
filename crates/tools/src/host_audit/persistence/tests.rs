use super::*;

#[test]
fn a_unit_listing_is_read_one_unit_a_line() {
	let listing = "sshd.service                          enabled enabled\n\
			pacman-cache.timer                    enabled enabled\n\
			updatedb.timer                        disabled disabled\n\
			\n\
			8 units listed.\n";
	let units = parse_unit_listing(listing);
	assert_eq!(units, ["sshd.service", "pacman-cache.timer"]);
}

#[test]
fn a_cron_line_is_its_schedule_and_its_program_and_nothing_more() {
	// The system table carries a user field between the schedule and the command.
	assert_eq!(
		parse_cron_line("17 *  * * *   root    cd / && run-parts --report /etc/cron.hourly"),
		Some("cron 17 * * * * · program cd".to_string())
	);
	// A personal crontab has no user field.
	assert_eq!(
		parse_cron_line("*/5 * * * * /home/blue/.local/bin/poll --quiet --token-file x"),
		Some("cron */5 * * * * · program /home/blue/.local/bin/poll".to_string())
	);
	// Comments and environment lines are not schedules.
	assert_eq!(parse_cron_line("# m h dom mon dow user command"), None);
	assert_eq!(parse_cron_line("SHELL=/bin/sh"), None);
}

const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJl3zMxJ8obXr3AlzV6Hu9D5jTBcB+kXDuY\
		 Pulb9ZUrO blue@bench";

#[test]
fn a_keys_line_is_read_as_its_fingerprint_its_type_and_its_comment() {
	let (fingerprint, kind, comment) = parse_key_line(KEY).expect("parsed");
	assert_eq!(kind, "ssh-ed25519");
	assert_eq!(comment, "blue@bench");
	// The fingerprint is the SHA-256 of the decoded blob, unpadded base64: the same key
	// always carries the same fingerprint, and no part of the key itself is printed.
	assert!(fingerprint.starts_with("SHA256:"));
	assert_eq!(fingerprint.len(), "SHA256:".len() + 43);
	// A comment carrying a path is a comment, and nothing is read from it.
	let (_, _, comment) = parse_key_line(
		"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJl3zMxJ8obXr3AlzV6Hu9D5jTBcB+kXDuYPulb9ZUrO \
			 deployed 2026-11-30 by hand",
	)
	.expect("parsed");
	assert_eq!(comment, "deployed 2026-11-30 by hand");
	assert!(parse_key_line("# a comment").is_none());
	assert!(parse_key_line("").is_none());
	assert!(parse_key_line("not-a-key line here").is_none());
}
