use super::super::common::cut_credentials;
use super::*;

const TCP: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
		0: 0100007F:0277 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12345\n\
		1: 08080808:001A 9EFEC7A4:9C41 01 00000000:00000000 00:00000000 00000000     0        0 23456\n";

#[test]
fn the_socket_tables_are_read_as_the_kernel_writes_them() {
	let sockets = parse_proc_net(TCP);
	assert_eq!(sockets.len(), 2);
	assert_eq!(sockets[0].local, "127.0.0.1:631");
	assert_eq!(sockets[0].state, "0A");
	assert_eq!(sockets[0].uid, 1000);
	assert_eq!(sockets[0].inode, 12345);
	// The remote end of a connection is read the same way, big endian per word.
	assert_eq!(sockets[1].remote, "164.199.254.158:40001");
	assert_eq!(sockets[1].state, "01");
	// A line of another shape is left out, not guessed at.
	assert!(parse_proc_net("0: short line\n").is_empty());
}

#[test]
fn an_ipv6_address_is_read_from_its_four_words() {
	// ::1 written as the kernel writes it: four zero words with the last one `01` in its
	// high byte position.
	let sockets = parse_proc_net(
		"  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
			 0: 00000000000000000000000001000000:0016 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 999\n",
	);
	assert_eq!(sockets[0].local, "[::1]:22");
	// A global address keeps its groups in order, each word of the kernel's reversed into
	// bytes, and the longest zero run collapses.
	let sockets = parse_proc_net(
		"  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
			 0: 41534E4900000000B90EDB2600000000:01BB 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 998\n",
	);
	assert_eq!(sockets[0].local, "[494e:5341::26db:eb9:0:0]:443");
}

#[test]
fn credentials_are_cut_out_of_a_proxys_address() {
	assert_eq!(
		cut_credentials("http://blue:red@proxy.internal:3128"),
		"http://[credentials cut]@proxy.internal:3128"
	);
	assert_eq!(
		cut_credentials("socks5://proxy.internal:1080"),
		"socks5://proxy.internal:1080"
	);
	assert_eq!(cut_credentials("no scheme at all"), "no scheme at all");
}
