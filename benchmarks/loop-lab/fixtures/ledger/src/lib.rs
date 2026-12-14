//! The ledger: every day's posted entries, held in the entry modules and re-exported here, so
//! a reader reaches day 17's rows without naming the directory they live in.

pub mod ledger;

pub use ledger::*;
