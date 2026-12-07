//! The `listeners` layer: what listens, on which address and port, and the process behind it
//! where its file descriptors are readable; and the connections out, by remote address and
//! process.
//!
//! The socket tables of `/proc/net` are read directly, so no command runs and nothing is
//! asked of the network. A socket belongs to a process through its inode: only this account's
//! processes carry readable file descriptors, and another account's are named as needing root.

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::common::{Layer, TABLE_ROWS};

/// One socket of a `/proc/net` table, as far as the table itself describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Socket {
	pub(super) local: String,
	pub(super) remote: String,
	/// The kernel's state byte, as `0A` for a listening TCP socket.
	pub(super) state: String,
	/// The account the socket is bound by, as the table says it.
	pub(super) uid: u32,
	pub(super) inode: u64,
}

/// Parse one `/proc/net/{tcp,tcp6,udp,udp6}` table. Columns are fixed by the kernel: the
/// local and remote addresses are hex with the port last, the state follows, and the inode is
/// the tenth field. Lines of another shape are left out.
pub(super) fn parse_proc_net(text: &str) -> Vec<Socket> {
	text.lines()
		.skip(1)
		.filter_map(|line| {
			let fields: Vec<&str> = line.split_whitespace().collect();
			if fields.len() < 10 {
				return None;
			}
			let local = decode_address(fields[1])?;
			let remote = decode_address(fields[2])?;
			let state = fields[3].to_string();
			let uid = fields[7].parse::<u32>().ok()?;
			let inode = fields[9].parse::<u64>().ok()?;
			Some(Socket {
				local,
				remote,
				state,
				uid,
				inode,
			})
		})
		.collect()
}

/// An address of a `/proc/net` table as `1.2.3.4:80` or `[::1]:80`. The kernel writes an IPv4
/// address as eight hex digits, least significant byte first, and an IPv6 one as four such
/// words; the port is plain hex.
fn decode_address(field: &str) -> Option<String> {
	let (address, port) = field.split_once(':')?;
	let port = u16::from_str_radix(port, 16).ok()?;
	if address.len() == 8 {
		let word = u32::from_str_radix(address, 16).ok()?;
		return Some(format!(
			"{}.{}.{}.{}:{port}",
			word & 0xff,
			(word >> 8) & 0xff,
			(word >> 16) & 0xff,
			(word >> 24) & 0xff
		));
	}
	let mut bytes = Vec::with_capacity(16);
	for word in address.as_bytes().as_chunks::<8>().0 {
		let piece = std::str::from_utf8(word).ok()?;
		let value = u32::from_str_radix(piece, 16).ok()?;
		bytes.push((value & 0xff) as u8);
		bytes.push(((value >> 8) & 0xff) as u8);
		bytes.push(((value >> 16) & 0xff) as u8);
		bytes.push(((value >> 24) & 0xff) as u8);
	}
	if bytes.len() != 16 {
		return None;
	}
	Some(format!("[{}]:{port}", format_ipv6(&bytes)))
}

/// The sixteen bytes as a compressed IPv6 address.
fn format_ipv6(bytes: &[u8]) -> String {
	let groups: Vec<String> = bytes
		.as_chunks::<2>()
		.0
		.iter()
		.map(|pair| format!("{:x}", u16::from_be_bytes(*pair)))
		.collect();
	// The longest run of zero groups collapses to `::`, as the address is usually written.
	let mut best: (usize, usize) = (0, 0);
	let mut run = 0;
	for (at, group) in groups
		.iter()
		.chain(std::iter::once(&String::new()))
		.enumerate()
	{
		if group == "0" {
			run += 1;
		} else {
			if run > best.1 && run > 1 {
				best = (at - run, run);
			}
			run = 0;
		}
	}
	if best.1 < 2 {
		return groups.join(":");
	}
	format!(
		"{}::{}",
		groups[..best.0].join(":"),
		groups[best.0 + best.1..].join(":")
	)
}

/// Which process holds each socket's file descriptor: one walk of `/proc/[pid]/fd`, reading
/// the `socket:[inode]` links this account may read. Another account's are not readable
/// without root, and are named as such rather than guessed at.
async fn holders() -> BTreeMap<u64, (u32, String)> {
	let mut map = BTreeMap::new();
	let mut entries = match tokio::fs::read_dir("/proc").await {
		Ok(entries) => entries,
		Err(_) => return map,
	};
	while let Ok(Some(entry)) = entries.next_entry().await {
		let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
			continue;
		};
		let mut fds = match tokio::fs::read_dir(entry.path().join("fd")).await {
			Ok(fds) => fds,
			Err(_) => continue,
		};
		while let Ok(Some(fd)) = fds.next_entry().await {
			let Ok(link) = tokio::fs::read_link(fd.path()).await else {
				continue;
			};
			let link = link.to_string_lossy().to_string();
			let Some(inode) = link
				.strip_prefix("socket:[")
				.and_then(|rest| rest.strip_suffix(']'))
				.and_then(|inode| inode.parse::<u64>().ok())
			else {
				continue;
			};
			map.entry(inode).or_insert((pid, executable_of(pid)));
		}
	}
	map
}

/// The executable as the filesystem shows it: what `/proc/<pid>/exe` points at. Not readable
/// for another account's process without root, and the layer says so.
fn executable_of(pid: u32) -> String {
	match std::fs::read_link(PathBuf::from(format!("/proc/{pid}/exe"))) {
		Ok(exe) => exe.to_string_lossy().to_string(),
		Err(_) => format!("(the executable of {pid} is not readable without root)"),
	}
}

/// The account names, as `/etc/passwd` has them. A uid with no name there is shown as the
/// number it is.
fn account(uid: u32, passwd: &BTreeMap<u32, String>) -> String {
	passwd
		.get(&uid)
		.map(String::as_str)
		.unwrap_or("name unreadable")
		.to_string()
}

/// `/etc/passwd` as uid to name, from [`common`](super::common).
fn passwd_map() -> BTreeMap<u32, String> {
	super::common::passwd_map()
}

/// The TCP states that are a connection rather than a listen.
fn is_connection(state: &str) -> bool {
	!matches!(state, "0A" | "07")
}

/// The layer's rows: the listening sockets first, then the connections out.
pub(super) async fn read() -> Layer {
	let mut layer = Layer::new("listeners");
	let passwd = passwd_map();
	let mut listening = Vec::new();
	let mut outbound = Vec::new();
	for table in [
		"/proc/net/tcp",
		"/proc/net/tcp6",
		"/proc/net/udp",
		"/proc/net/udp6",
	] {
		let text = match std::fs::read_to_string(table) {
			Ok(text) => text,
			Err(_) => {
				layer
					.gaps
					.push(format!("{table} was not readable (was it moved?)"));
				continue;
			}
		};
		for socket in parse_proc_net(&text) {
			if socket.state == "0A" {
				listening.push(socket);
			} else if table.contains("tcp") && is_connection(&socket.state) {
				outbound.push(socket);
			}
		}
	}
	let who = holders().await;
	let mut unreadable = 0usize;
	let mut rows = Vec::new();
	for (direction, sockets) in [("listen", &listening), ("out", &outbound)] {
		for socket in sockets {
			let owner = match who.get(&socket.inode) {
				Some((pid, exe)) => {
					format!("pid {pid} {exe} run by {}", account(socket.uid, &passwd))
				}
				None => {
					unreadable += 1;
					format!(
						"the process behind it is not readable without root (uid {})",
						socket.uid
					)
				}
			};
			let mut text = match direction {
				"listen" => format!("{} listen {owner}", socket.local),
				_ => format!("{} -> {} {owner}", socket.local, socket.remote),
			};
			// A temporary directory, or a home: where a tool that should not be there runs
			// from. The processes layer flags the whole table; here only the sockets behind
			// one are marked, by the same rule.
			if who.get(&socket.inode).is_some_and(|(_, exe)| notable(exe)) {
				text.insert_str(0, "! ");
			}
			rows.push(text);
		}
	}
	layer.rows = rows;
	if unreadable > 0 {
		layer.gaps.push(format!(
			"{unreadable} socket(s) belong to another account; `ss -lntp` with root names \
			 their processes (not run here)"
		));
	}
	layer.said = format!(
		"{} listening socket(s), {} connection(s) out",
		listening.len(),
		outbound.len()
	);
	layer.capped(TABLE_ROWS * 2);
	layer
}

/// Whether an executable sits where a program that the system installed does not: a temporary
/// directory, or a home. The processes layer flags its whole table by the same rule.
pub(super) fn notable(exe: &str) -> bool {
	let path = exe.split(" (deleted)").next().unwrap_or(exe);
	path.starts_with("/tmp/")
		|| path.starts_with("/dev/shm/")
		|| path.starts_with("/var/tmp/")
		|| path.starts_with("/run/user/")
		|| path.starts_with("/home/")
		|| path.starts_with("/root/")
}

#[cfg(test)]
mod tests {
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
}
