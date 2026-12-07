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
mod tests {
	use std::path::{Path, PathBuf};
	use std::sync::Arc;

	use super::add::LibraryAddArgs;
	use crate::workspace::{SwarmTaskContext, with_task_workspace};
	use refinery_base::{paths::CanonicalizeExt, zip::pack};
	use refinery_memory::Store;

	pub(super) const HULLS: &str = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
<row r="1"><c r="A1" t="inlineStr"><is><t>Hull</t></is></c><c r="B1" t="inlineStr"><is><t>Cost</t></is></c><c r="C1" t="inlineStr"><is><t>Note</t></is></c></row>
<row r="2"><c r="A2" t="inlineStr"><is><t>DDG-1000</t></is></c><c r="B2"><v>4400000000</v></c><c r="C2"><v>12.5</v></c></row>
<row r="4"><c r="A4" t="inlineStr"><is><t>  FFG-62  </t></is></c><c r="B4"><v>1.1</v></c></row>
</sheetData></worksheet>"#;

	pub(super) const YARDS: &str = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
<row r="1"><c r="A1" t="inlineStr"><is><t>Yard</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Bath</t></is></c></row>
</sheetData></worksheet>"#;

	/// A workspace of this test's own, removed when it ends.
	pub(super) struct Scratch(PathBuf);

	impl Scratch {
		pub(super) fn new(tag: &str) -> Self {
			let path = std::env::temp_dir()
				.join(format!("refinery-library-{tag}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&path);
			std::fs::create_dir_all(&path).unwrap();
			// The system's own path for it, without Windows' verbatim prefix: a workspace is compared
			// canonicalized.
			Self(path.canonicalize_plain().unwrap())
		}

		pub(super) fn path(&self) -> &Path {
			&self.0
		}
	}

	impl Drop for Scratch {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	/// The work runs with the scratch directory as its workspace.
	pub(super) async fn in_workspace<R>(
		scratch: &Scratch,
		work: impl Future<Output = R>,
	) -> R {
		let mut context = SwarmTaskContext::new_root(1, 4);
		context.root = scratch.path().to_path_buf();
		with_task_workspace(context, work).await
	}

	pub(super) fn write(scratch: &Scratch, name: &str, bytes: &[u8]) {
		let path = scratch.path().join(name);
		std::fs::create_dir_all(path.parent().unwrap()).unwrap();
		std::fs::write(path, bytes).unwrap();
	}

	/// A workbook with the sheets given, as Office writes one: inline strings and numbers.
	pub(super) fn workbook(sheets: &[(&str, &str)]) -> Vec<u8> {
		let listed = sheets
			.iter()
			.enumerate()
			.map(|(at, (name, _))| {
				format!(
					"<sheet name=\"{name}\" sheetId=\"{}\" r:id=\"rId{}\"/>",
					at + 1,
					at + 1
				)
			})
			.collect::<String>();
		let links = sheets
			.iter()
			.enumerate()
			.map(|(at, _)| {
				format!("<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{}.xml\"/>", at + 1, at + 1)
			})
			.collect::<String>();
		let types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/></Types>"#.to_string();
		let roots = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
		let book = format!(
			r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{listed}</sheets></workbook>"#
		);
		let rels = format!(
			r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{links}</Relationships>"#
		);
		let paths: Vec<String> = (1..=sheets.len())
			.map(|at| format!("xl/worksheets/sheet{at}.xml"))
			.collect();
		let mut files: Vec<(&str, &[u8], bool)> = vec![
			("[Content_Types].xml", types.as_bytes(), false),
			("_rels/.rels", roots.as_bytes(), false),
			("xl/workbook.xml", book.as_bytes(), false),
			("xl/_rels/workbook.xml.rels", rels.as_bytes(), false),
		];
		for (path, (_, xml)) in paths.iter().zip(sheets) {
			files.push((path.as_str(), xml.as_bytes(), false));
		}
		pack(&files)
	}

	pub(super) async fn kept_store() -> Arc<Store> {
		let pool = sqlx::sqlite::SqlitePoolOptions::new()
			.max_connections(1)
			.connect("sqlite::memory:")
			.await
			.unwrap();
		refinery_memory::MIGRATOR.run(&pool).await.unwrap();
		let store = Arc::new(Store::on(pool, "/work/app"));
		refinery_memory::install_for_tests(Arc::clone(&store));
		store
	}

	pub(super) fn add(file: &str) -> LibraryAddArgs {
		LibraryAddArgs {
			file: file.to_string(),
		}
	}
}
