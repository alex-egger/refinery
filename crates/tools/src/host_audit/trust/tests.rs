use super::*;

const HOSTS: &str = "# Static table lookup for host names.\n\
		127.0.0.1        localhost\n\
		::1              localhost\n\
		127.0.1.1        bench.internal bench\n\
		203.0.113.9      updates.example cdn.example\n";

#[test]
fn the_hosts_lines_that_are_not_this_machine_are_the_findings() {
	let lines = parse_hosts(HOSTS, "bench");
	let others: Vec<&HostLine> = lines.iter().filter(|line| !line.own).collect();
	assert_eq!(others.len(), 1, "{lines:?}");
	assert_eq!(others[0].address, "203.0.113.9");
	assert_eq!(others[0].names, "updates.example cdn.example");
	let own: Vec<&HostLine> = lines.iter().filter(|line| line.own).collect();
	assert_eq!(
		own.len(),
		3,
		"the loopback names and the machine's own are its: {lines:?}"
	);
}

#[test]
fn a_hosts_file_that_only_names_itself_has_no_finding() {
	let lines = parse_hosts("127.0.0.1 localhost\n::1 localhost\n", "bench");
	assert!(lines.iter().all(|line| line.own));
}
