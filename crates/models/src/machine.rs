//! What this machine has, and how a model of a given size sits in it: how much room a model
//! needs beside its weights, whether it fits, and how fast it can be expected to answer.
//!
//! Every threshold here is an estimate, good enough to sort a list and to warn before a large
//! download starts. What settles whether a model really runs on this machine is the check that
//! follows an install ([`crate::local::check`]), which asks the engine itself.

use std::path::Path;

use sysinfo::{Disks, MemoryRefreshKind, RefreshKind, System};

/// Half a gigabyte, at least, beside the weights.
const BESIDE: u64 = 512 * 1024 * 1024;
/// One gigabyte, for the thresholds that are written in them.
const GIGA: u64 = 1_000_000_000;

/// What this machine has, in bytes. Zero where a value could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Machine {
	/// How much memory this machine has in all.
	pub memory: u64,
	/// Room left on the disk the models are kept on.
	pub free_disk: u64,
}

/// What the machine has: how much memory it holds in all, and how much room is left on the disk
/// the models are kept on. Either is zero where it could not be read.
pub fn machine() -> Machine {
	Machine {
		memory: total_memory(),
		free_disk: free_beside(refinery_base::cache_dir().as_deref()),
	}
}

/// How much memory this machine has in all, or zero where it could not be read.
fn total_memory() -> u64 {
	let Ok(system) = System::new_with_specifics(
		RefreshKind::nothing().with_memory(MemoryRefreshKind::everything()),
	) else {
		return 0;
	};
	system.total_memory()
}

/// The room left on the disk that holds `path`, or zero where no disk holds it or none could be
/// read.
fn free_beside(path: Option<&Path>) -> u64 {
	let Some(path) = path else { return 0 };
	let Ok(disks) = Disks::new_with_refreshed_list() else {
		return 0;
	};
	// The disk whose mount point holds the path: of those that are a prefix of it, the longest,
	// so a path under a mount inside a mount is read against the inner one.
	disks
		.iter()
		.filter(|disk| path.starts_with(disk.mount_point()))
		.max_by_key(|disk| disk.mount_point().as_os_str().len())
		.map_or(0, |disk| disk.available_space())
}

/// What a model of `bytes` needs on this machine: its file, and a quarter of it more (at least
/// half a gigabyte) for what the engine holds beside the weights while it answers. An estimate.
pub fn needs(bytes: u64) -> u64 {
	let beside = (bytes / 4).max(BESIDE);
	bytes.saturating_add(beside)
}

/// How a model of `bytes` sits in `machine`, by what it needs against the memory there is. An
/// estimate: a third of the memory or less is comfortable, half fits, two thirds is tight, and
/// past that the model is too big; [`Fit::Unknown`] where the memory could not be read.
pub fn fit(bytes: u64, machine: Machine) -> Fit {
	if machine.memory == 0 {
		return Fit::Unknown;
	}
	// Multiplied out rather than divided, so the boundaries land where the words say they do.
	let need = needs(bytes);
	if need * 3 <= machine.memory {
		Fit::Comfortable
	} else if need * 2 <= machine.memory {
		Fit::Fits
	} else if need * 3 <= machine.memory * 2 {
		Fit::Tight
	} else {
		Fit::TooBig
	}
}

/// How a model sits in this machine's memory, judged by [`fit`], which is an estimate checked for
/// real by the call after an install.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
	/// The memory could not be read, so the model was not judged.
	Unknown,
	/// What it needs is a third of the memory or less.
	Comfortable,
	/// What it needs is half the memory or less.
	Fits,
	/// What it needs is two thirds of the memory or less.
	Tight,
	/// What it needs is more than two thirds of the memory.
	TooBig,
}

impl Fit {
	/// The word for the screen.
	pub fn word(self) -> &'static str {
		match self {
			Fit::Unknown => "not judged",
			Fit::Comfortable => "comfortable",
			Fit::Fits => "fits",
			Fit::Tight => "tight",
			Fit::TooBig => "too big for this machine",
		}
	}
}

/// The largest model that is comfortable in `memory`: the largest `bytes` whose [`needs`] stay
/// within a third of it. Zero where nothing is comfortable.
pub fn comfortable(memory: u64) -> u64 {
	// Found by bisection: `needs` changes its rule once, at half a gigabyte of its own, and the
	// algebra of both branches by hand runs against the same boundary.
	let mut low = 0;
	let mut high = memory;
	while low < high {
		let middle = low + (high - low).div_ceil(2);
		if needs(middle) * 3 <= memory {
			low = middle;
		} else {
			high = middle - 1;
		}
	}
	low
}

/// The pace a model answers at on this machine's processor, by the parameters it computes with
/// per token. A mixture-of-experts model computes with its active parameters, not all of them.
/// An estimate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pace {
	/// No count was given, so the pace was not judged.
	Unknown,
	/// Rounds to two billion parameters computing or fewer.
	Quick,
	/// Rounds to four billion or fewer.
	Steady,
	/// Rounds to eight billion or fewer.
	Slow,
	/// Rounds to more than that.
	VerySlow,
}

impl Pace {
	/// The word for the screen.
	pub fn word(self) -> &'static str {
		match self {
			Pace::Unknown => "of unknown pace",
			Pace::Quick => "quick",
			Pace::Steady => "steady",
			Pace::Slow => "slow",
			Pace::VerySlow => "very slow",
		}
	}
}

/// The pace of a model that computes with `active` parameters per token, `None` where no count is
/// known. An estimate, counted to the nearest billion: two and under quick, four steady, eight
/// slow, more very slow.
pub fn pace(active: Option<u64>) -> Pace {
	let Some(active) = active else {
		return Pace::Unknown;
	};
	// To the nearest billion, because the word should follow a model's name: one named for four
	// billion has 4.02 of them, and is not the slower for two hundredths.
	let billions = active.saturating_add(GIGA / 2) / GIGA;
	if billions <= 2 {
		Pace::Quick
	} else if billions <= 4 {
		Pace::Steady
	} else if billions <= 8 {
		Pace::Slow
	} else {
		Pace::VerySlow
	}
}

/// One line for the screen, e.g. `62 GB of memory · 2.4 TB free · comfortable up to about
/// 20 GB`, or, where the memory could not be read, a plain sentence that says so.
pub fn machine_line(machine: Machine) -> String {
	if machine.memory == 0 {
		return "how much memory this machine has could not be read, so no model is judged \
		        against it"
			.to_string();
	}
	format!(
		"{} of memory · {} free · comfortable up to about {}",
		size(machine.memory),
		size(machine.free_disk),
		size(comfortable(machine.memory))
	)
}

/// A size as the screen reads it here: gigabytes, and terabytes from one up.
fn size(bytes: u64) -> String {
	if bytes >= 1_000_000_000_000 {
		format!("{:.1} TB", bytes as f64 / 1_000_000_000_000.0)
	} else {
		format!("{:.0} GB", bytes as f64 / 1_000_000_000.0)
	}
}

#[cfg(test)]
mod tests;
