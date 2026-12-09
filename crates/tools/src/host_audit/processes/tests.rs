use super::*;

const STAT: &str = "4213 (some worker) S 1 4213 4213 0 -1 4194304 0 0 0 0 12 3 0 0 20 0 1 0 \
		1234567 23456789 320 18446744073709551615 1 1 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0\n";

#[test]
fn a_stat_line_is_read_past_its_command_parentheses() {
	let boot = 1_796_500_000;
	let (pid, started) = parse_stat(STAT, boot).expect("parsed");
	assert_eq!(pid, 4213);
	// Start time is the boot time plus the ticks, at one hundredth of a second.
	assert_eq!(started, boot + 12345);
	// A command holding a parenthesis does not end the command early.
	let odd = STAT.replace("some worker", "weird (name)");
	let (pid, _) = parse_stat(&odd, boot).expect("parsed");
	assert_eq!(pid, 4213);
	assert!(parse_stat("nothing here", boot).is_none());
}

#[test]
fn a_process_running_from_where_nothing_installed_lives_is_flagged() {
	assert!(notable("/tmp/.cache/payload"));
	assert!(notable("/dev/shm/worker"));
	assert!(notable("/var/tmp/x"));
	assert!(notable("/run/user/1000/helper"));
	assert!(notable("/home/blue/.local/bin/thing"));
	assert!(!notable("/usr/bin/systemd"));
	assert!(!notable(""));
}
