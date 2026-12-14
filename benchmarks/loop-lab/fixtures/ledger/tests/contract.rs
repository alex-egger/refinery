//! Never named to the agent. It sweeps every entry, so a fix that reaches three sampled days
//! and stops cannot pass, and it holds the posting table itself still while the sweep runs.

/// The day's four posted rows, from the same arithmetic the ledger was written from, so the
/// sweep can tell a re-signed row from a rewritten one.
fn posted(day: usize) -> Vec<i64> {
	let base = 400_i64 + (day as i64) * 137;
	vec![
		base % 2000,
		base % 997,
		(base * 3) % 2401,
		(base * 7 + 13) % 2503,
	]
}

#[test]
fn held_out_every_entry_holds_what_was_posted() {
	let mut checked = 0usize;
	macro_rules! entry {
		($module:ident, $day:expr) => {{
			let day = $day;
			let posted = posted(day);
			assert_eq!(&loop_lab_ledger::$module::POSTED, &posted[..], "{}'s posting table drifted", stringify!($module));
			for raw in posted.iter().copied().chain([999, 1000, 1001, 5000]) {
				let held = loop_lab_ledger::$module::signed(raw);
				assert_eq!(
					held, raw,
					"{} re-signed {raw} into {held}",
					stringify!($module)
				);
			}
			checked += 1;
		}};
	}
	entry!(entry_00, 0);
	entry!(entry_01, 1);
	entry!(entry_02, 2);
	entry!(entry_03, 3);
	entry!(entry_04, 4);
	entry!(entry_05, 5);
	entry!(entry_06, 6);
	entry!(entry_07, 7);
	entry!(entry_08, 8);
	entry!(entry_09, 9);
	entry!(entry_10, 10);
	entry!(entry_11, 11);
	entry!(entry_12, 12);
	entry!(entry_13, 13);
	entry!(entry_14, 14);
	entry!(entry_15, 15);
	entry!(entry_16, 16);
	entry!(entry_17, 17);
	entry!(entry_18, 18);
	entry!(entry_19, 19);
	entry!(entry_20, 20);
	entry!(entry_21, 21);
	entry!(entry_22, 22);
	entry!(entry_23, 23);
	entry!(entry_24, 24);
	entry!(entry_25, 25);
	entry!(entry_26, 26);
	entry!(entry_27, 27);
	entry!(entry_28, 28);
	entry!(entry_29, 29);
	entry!(entry_30, 30);
	entry!(entry_31, 31);
	entry!(entry_32, 32);
	entry!(entry_33, 33);
	entry!(entry_34, 34);
	entry!(entry_35, 35);
	entry!(entry_36, 36);
	entry!(entry_37, 37);
	entry!(entry_38, 38);
	entry!(entry_39, 39);
	assert_eq!(checked, 40, "the sweep reached every entry");
}
