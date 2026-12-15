use super::*;

/// Twelve gigabytes, a size the four boundaries of [`fit`] land inside cleanly.
const TWELVE: u64 = 12 * GIGA;

#[test]
fn a_model_needs_its_file_and_a_quarter_more_at_least_half_a_gigabyte() {
	// The floor holds where a quarter of the file is smaller than it.
	assert_eq!(needs(0), BESIDE);
	assert_eq!(needs(GIGA), GIGA + BESIDE);
	// From two gigabytes up, the quarter is the larger.
	assert_eq!(needs(2 * GIGA), 2 * GIGA + BESIDE);
	assert_eq!(needs(8 * GIGA), 8 * GIGA + 2 * GIGA);
	assert_eq!(needs(20 * GIGA), 25 * GIGA);
	assert_eq!(
		needs(u64::MAX),
		u64::MAX,
		"a size that cannot be held stays whole"
	);
}

#[test]
fn a_model_fits_by_what_it_needs_against_the_memory() {
	// The boundaries, at twelve gigabytes: comfortable to a third of it, fits to a half, tight
	// to two thirds, and past that nothing. The file that lands exactly on a line is read by
	// the kinder of the two sides of it.
	let machine = Machine {
		memory: TWELVE,
		free_disk: 0,
	};
	// `needs(3.2 GB)` is 4 GB, exactly a third.
	assert_eq!(fit(3_200_000_000, machine), Fit::Comfortable);
	assert_eq!(fit(3_200_000_001, machine), Fit::Fits);
	// `needs(4.8 GB)` is 6 GB, exactly a half.
	assert_eq!(fit(4_800_000_000, machine), Fit::Fits);
	assert_eq!(fit(4_800_000_001, machine), Fit::Tight);
	// `needs(6.4 GB)` is 8 GB, exactly two thirds.
	assert_eq!(fit(6_400_000_000, machine), Fit::Tight);
	assert_eq!(fit(6_400_000_001, machine), Fit::TooBig);
	assert_eq!(fit(TWELVE, machine), Fit::TooBig);
	// The ordering runs from Unknown to TooBig, so a list can sort by it.
	assert!(
		Fit::Unknown < Fit::Comfortable && Fit::Fits < Fit::Tight && Fit::Tight < Fit::TooBig
	);
}

#[test]
fn a_model_in_a_machine_whose_memory_cannot_be_read_is_not_judged() {
	let unread = Machine {
		memory: 0,
		free_disk: 0,
	};
	for bytes in [0, BESIDE, TWELVE, u64::MAX] {
		assert_eq!(fit(bytes, unread), Fit::Unknown);
	}
}

#[test]
fn the_largest_comfortable_model_stays_within_a_third_across_many_sizes() {
	let sizes = [
		0,
		BESIDE,
		2 * GIGA,
		6 * GIGA,
		8 * GIGA,
		12 * GIGA,
		16 * GIGA,
		24 * GIGA,
		32 * GIGA,
		62 * GIGA,
		128 * GIGA,
		1_000_000_000_000,
	];
	for memory in sizes {
		let largest = comfortable(memory);
		// Where even the empty model needs more than a third of the memory, nothing is
		// comfortable, and the answer is that none is.
		if needs(0) * 3 > memory {
			assert_eq!(largest, 0, "{memory}: nothing comfortable");
			continue;
		}
		assert!(
			needs(largest) * 3 <= memory,
			"{memory}: {largest} needs {}",
			needs(largest)
		);
		// And one more byte of model is past the line: the answer is the largest, not merely one
		// that fits.
		if largest < memory {
			assert!(
				needs(largest + 1) * 3 > memory,
				"{memory}: {} still fits",
				largest + 1
			);
		}
	}
	assert_eq!(comfortable(0), 0, "no memory holds nothing comfortably");
	// On a machine too small even for the floor, nothing is comfortable; a little more memory
	// and something is, by more than the memory grew.
	assert_eq!(comfortable(GIGA), 0);
	assert!(comfortable(2 * GIGA) > 2 * comfortable(GIGA));
}

#[test]
fn the_pace_is_judged_by_the_parameters_that_compute() {
	let table = [
		(None, Pace::Unknown),
		(Some(0), Pace::Quick),
		(Some(1_200_000_000), Pace::Quick),
		// Counted to the nearest billion: a model named for four billion has 4.02 of them, as
		// Qwen3-4B does on the Hub, and one named for eight has 8.2; the word follows the name.
		(Some(2 * GIGA), Pace::Quick),
		(Some(2 * GIGA + GIGA / 2 - 1), Pace::Quick),
		(Some(2 * GIGA + GIGA / 2), Pace::Steady),
		(Some(3_600_000_000), Pace::Steady),
		(Some(4 * GIGA + 20_000_000), Pace::Steady),
		(Some(4 * GIGA + GIGA / 2), Pace::Slow),
		(Some(8 * GIGA + 200_000_000), Pace::Slow),
		(Some(8 * GIGA + GIGA / 2), Pace::VerySlow),
		(Some(30 * GIGA), Pace::VerySlow),
	];
	for (active, judged) in table {
		assert_eq!(pace(active), judged, "{active:?}");
	}
	assert!(Pace::Quick < Pace::Steady && Pace::Slow < Pace::VerySlow);
}

#[test]
fn the_words_say_how_a_model_sits_and_answers() {
	for (fit, word) in [
		(Fit::Unknown, "not judged"),
		(Fit::Comfortable, "comfortable"),
		(Fit::Fits, "fits"),
		(Fit::Tight, "tight"),
		(Fit::TooBig, "too big for this machine"),
	] {
		assert_eq!(fit.word(), word);
	}
	for (pace, word) in [
		(Pace::Unknown, "of unknown pace"),
		(Pace::Quick, "quick"),
		(Pace::Steady, "steady"),
		(Pace::Slow, "slow"),
		(Pace::VerySlow, "very slow"),
	] {
		assert_eq!(pace.word(), word);
	}
}

#[test]
fn the_machine_is_said_in_one_line() {
	let said = Machine {
		memory: 62 * GIGA,
		free_disk: 2_400_000_000_000,
	};
	assert_eq!(
		machine_line(said),
		format!(
			"62 GB of memory · 2.4 TB free · comfortable up to about {}",
			size(comfortable(said.memory))
		)
	);
	// A machine with no room left says so.
	let full = Machine {
		memory: 8 * GIGA,
		free_disk: 0,
	};
	assert!(machine_line(full).starts_with("8 GB of memory · 0 GB free · "));
	// Where the memory could not be read, a plain sentence instead of numbers.
	let unread = Machine {
		memory: 0,
		free_disk: 2_400_000_000_000,
	};
	assert!(
		machine_line(unread).contains("could not be read"),
		"{}",
		machine_line(unread)
	);
	assert!(!machine_line(unread).contains("·"));
}

#[test]
fn reading_the_machine_does_not_panic() {
	let machine = machine();
	if let Some(cache) = refinery_base::cache_dir() {
		assert_eq!(machine.free_disk, free_beside(Some(cache.as_path())));
	} else {
		assert_eq!(machine.free_disk, 0);
	}
}
