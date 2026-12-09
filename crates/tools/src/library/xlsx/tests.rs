use super::super::tests::{HULLS, Scratch, YARDS, in_workspace, workbook, write};
use super::*;

fn xlsx(file: &str) -> XlsxReadArgs {
	XlsxReadArgs {
		file: file.to_string(),
		sheet: None,
		range: None,
		max_chars: None,
	}
}

#[tokio::test]
async fn a_range_of_a_sheet_is_read_as_a_table() {
	let scratch = Scratch::new("xlsx");
	write(
		&scratch,
		"tables/hulls.xlsx",
		&workbook(&[("Hulls", HULLS), ("Yards", YARDS)]),
	);
	in_workspace(&scratch, async {
			assert_eq!(
				xlsx_read_exec(&xlsx("tables/hulls.xlsx")).unwrap(),
				"xlsx_read: tables/hulls.xlsx · sheet 1 \"Hulls\" · A1:C4 of A1:C4 · 4 rows × 3 columns · a date is as the sheet keeps it, in Excel's number form\n\
				 | Hull | Cost | Note |\n\
				 |---|---|---|\n\
				 | DDG-1000 | 4400000000 | 12.5 |\n\
				 |  |  |  |\n\
				 | FFG-62 | 1.1 |  |\n"
			);
			let mut ranged = xlsx("tables/hulls.xlsx");
			ranged.sheet = Some("Yards".to_string());
			let found = xlsx_read_exec(&ranged).unwrap();
			assert!(
				found.starts_with("xlsx_read: tables/hulls.xlsx · sheet 2 \"Yards\" · A1:A2 of A1:A2 · 2 rows × 1 column · "),
				"{found}"
			);
			assert!(found.ends_with("| Yard |\n|---|\n| Bath |\n"), "{found}");
			ranged.sheet = Some("1".to_string());
			ranged.range = Some("A2:C2".to_string());
			let found = xlsx_read_exec(&ranged).unwrap();
			assert!(found.contains("A2:C2 of A1:C4 · 1 row × 3 columns"), "{found}");
			assert!(
				found.ends_with("| DDG-1000 | 4400000000 | 12.5 |\n|---|---|---|\n"),
				"{found}"
			);
			ranged.range = Some("B:B".to_string());
			let found = xlsx_read_exec(&ranged).unwrap();
			assert!(found.contains("B1:B4 of A1:C4 · 4 rows × 1 column · "), "{found}");
			assert!(found.contains("| Cost |\n|---|\n| 4400000000 |\n|  |\n| 1.1 |\n"), "{found}");
			ranged.range = Some("C2:C4".to_string());
			let found = xlsx_read_exec(&ranged).unwrap();
			assert!(found.ends_with("| 12.5 |\n|---|\n|  |\n|  |\n"), "{found}");

			for (sheet, range, wanted) in [
				(Some("Nope"), None, "there is no sheet \"Nope\" in tables/hulls.xlsx: Hulls, Yards"),
				(Some("9"), None, "there is no sheet \"9\""),
				(None, Some("Z99"), "nothing in that range of sheet \"Hulls\""),
				(None, Some("B2:x"), "`B2:x` is not a range"),
				(None, Some("C2:A1"), "C2:A1 starts after it ends"),
			] {
				let mut call = xlsx("tables/hulls.xlsx");
				call.sheet = sheet.map(str::to_string);
				call.range = range.map(str::to_string);
				let said = match xlsx_read_exec(&call) {
					Ok(found) => panic!("the call was followed: {found}"),
					Err(error) => error.to_string(),
				};
				assert!(said.contains(wanted), "{said}");
			}
			assert!(xlsx_read_exec(&xlsx("tables/none.xlsx")).is_err());
			assert!(xlsx_read_exec(&xlsx("notes.md")).is_err());
		})
		.await;
}

#[test]
fn cells_are_read_as_a_person_reads_them() {
	assert_eq!(cell(&Data::String("  x y ".to_string())), "x y");
	assert_eq!(cell(&Data::Float(12.0)), "12");
	assert_eq!(cell(&Data::Float(12.5)), "12.5");
	assert_eq!(cell(&Data::Float(1e16)), "10000000000000000");
	assert_eq!(cell(&Data::Empty), "");
	assert_eq!(column_of("A"), Some(0));
	assert_eq!(column_of("C"), Some(2));
	assert_eq!(column_of("AA"), Some(26));
	assert_eq!(column_of("ZZZ"), None);
	assert_eq!(place("B2"), Some((Some(1), Some(1))));
	assert_eq!(place("A"), Some((None, Some(0))));
	assert_eq!(place("3"), Some((Some(2), None)));
	assert_eq!(place(""), None);
	assert_eq!(place("B2x"), None);
	assert_eq!(place("ZZZ1"), None);
	assert_eq!(named(0, 0), "A1");
	assert_eq!(named(1, 27), "AB2");
	assert_eq!(counted(1, "row"), "1 row");
	assert_eq!(counted(3, "column"), "3 columns");
	assert_eq!(Kind::of(Path::new("A/Budget.PDF")), Some(Kind::Pdf));
	assert_eq!(Kind::of(Path::new("a.exe")), None);
}
