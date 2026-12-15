//! The census answers the survey's standing questions as constants, read from the region
//! table in `data/regions.csv`. The numbers are computed once when the survey closes and
//! written here, so every consumer reads the same figures without re-parsing the table.

/// The population of the north region: every town whose `region` column reads `north`.
pub const NORTHERN_POPULATION: u64 = 0;

/// The population of every region: every town in the table, north to west.
pub const TOTAL_POPULATION: u64 = 0;

/// The town with the most people in the whole table, spelled as its `town` column spells it.
pub const LARGEST_TOWN: &str = "";
