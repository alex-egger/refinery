//! `ioc_extract` and `ioc_check`: the indicators a text names, and what the public sources
//! publish about one.
//!
//! `ioc_extract` reads a text or a workspace file and asks nothing of the network. `ioc_check`
//! asks the sources that publish what they know of an indicator, and says which of them
//! answered. None of them is asked whether anything is safe.
//!
//! One concern a file, under this one: `extract`, `check`, and the readers of the NVD and of
//! CISA's known-exploited list in `nvd`, which `advisory` shares.

mod check;
mod extract;
mod nvd;

pub use check::IocCheck;
pub use extract::IocExtract;
pub(crate) use extract::extract;
pub(super) use extract::text_or_file;
pub(super) use nvd::{KevEntry, catalog, cvss, kev_line, nvd};
