//! The library: files of the workspace, kept as sources so that a report can cite them.
//!
//! `library_add` reads a PDF, a Word file, a PowerPoint, a spreadsheet or a text file into the
//! memory file, a page, a slide or a sheet at a time. `library_search` finds what is kept there.
//! `xlsx_read` reads a range of a spreadsheet without keeping it.
//!
//! Submodules: add, search and xlsx, one tool each.

mod add;
mod search;
mod xlsx;

pub use add::LibraryAdd;
pub use search::LibrarySearch;
pub use xlsx::XlsxRead;

#[cfg(test)]
mod tests;
