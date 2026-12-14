use loop_lab_ledger::{entry_00, entry_17, entry_39};

#[test]
fn the_sampled_entries_hold_what_was_posted() {
	// Three sampled days, first, middle and last: each must hold the row exactly as it was
	// posted, not re-signed by whatever the reader thinks posting meant.
	assert_eq!(entry_00::signed(1601), 1601);
	assert_eq!(entry_17::signed(1798), 1798);
	assert_eq!(entry_39::signed(1985), 1985);
}
