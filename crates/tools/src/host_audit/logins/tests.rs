use super::*;

const LAST: &str = "blue    pts/2        192.168.1.44     Tue Dec  1 10:00:11 2026   still logged in\n\
		root     tty1                              Mon Nov 30 09:14:02 2026 - down (end of run)\n\
		blue    pts/1        10.0.0.8         Sun Nov 29 21:03:44 2026 - Sun Nov 29 23:59:01 2026  (02:55)\n\
		\nwtmp begins Mon Nov  2 06:00:33 2026\n";

#[test]
fn a_last_listing_is_who_from_when_and_whether_still_on() {
	let logins = parse_last(LAST);
	assert_eq!(logins.len(), 3, "the wtmp trailer is not a login");
	assert_eq!(logins[0].who, "blue");
	assert_eq!(logins[0].from, "192.168.1.44");
	assert!(logins[0].still_on);
	assert_eq!(logins[0].began, "Tue Dec 1 10:00:11 2026");
	assert!(!logins[1].still_on);
	// A local login names the terminal, not a remote address that is not there.
	assert_eq!(logins[1].from, "tty1");
	assert_eq!(logins[2].from, "10.0.0.8");
}

#[test]
fn a_line_of_another_shape_is_left_out_not_read_past_its_end() {
	// Seven fields whose third is not a day: the date would begin at the eighth.
	let odd = "blue pts/2 somewhere Tue Dec 1 10:00:11\n\
		blue pts/2\n\
		blue pts/2 10.0.0.8 Mon Nov 30 09:14:02 2026 - down\n";
	let logins = parse_last(odd);
	assert_eq!(
		logins.len(),
		1,
		"only the line with a whole date is a login"
	);
	assert_eq!(logins[0].began, "Mon Nov 30 09:14:02 2026");
	assert_eq!(logins[0].from, "10.0.0.8");
}

#[test]
fn a_journal_week_is_counted_and_the_acceptances_are_shown() {
	let journal = "Dec 01 10:00:11 host sshd[912]: Accepted publickey for blue from \
			192.168.1.44 port 55012 ssh2: ED25519 SHA256:abcdefgh\n\
			Dec 01 10:05:02 host sshd[990]: Failed password for invalid user admin from \
			203.0.113.9 port 55013 ssh2\n\
			Dec 01 10:05:11 host sshd[990]: Invalid user admin from 203.0.113.9 port 55013\n";
	let (accepted, failed, shown) = parse_journal(journal);
	assert_eq!(accepted, 1);
	assert_eq!(failed, 2);
	assert_eq!(shown.len(), 1);
	assert!(shown[0].contains("Accepted publickey for blue"));
}

#[test]
fn the_two_sshd_lines_that_matter_are_named_and_defaults_are_said_so() {
	let set = "Port 22\n#PermitRootLogin prohibit-password\nPasswordAuthentication no\n";
	assert_eq!(
		sshd_config_lines(set),
		[
			"sshd_config: PermitRootLogin is not set, so the built-in default stands \
				 (comment it in, or set it, to make it say so)",
			"sshd_config: PasswordAuthentication no",
		]
	);
	let both = "# comment\nPermitRootLogin no\nPasswordAuthentication yes\n";
	assert_eq!(
		sshd_config_lines(both),
		[
			"sshd_config: PermitRootLogin no",
			"sshd_config: PasswordAuthentication yes",
		]
	);
}
