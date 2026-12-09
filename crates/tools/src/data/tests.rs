use super::*;

fn rows(text: &str, delimiter: char) -> Profile {
	profile_csv(text, delimiter, 1_000).expect("profile parses")
}

#[test]
fn mixed_columns_get_types_nulls_ranges_and_top_values() {
	let text = "region,units,price,paid,\"note, with comma\"\nnorth,10,2.5,true,hello\nsouth,,3,true,\"quoted, cell\"\nnorth,5,1.25,false,hi\n\"east, west\",0,-2.0,N/A,bye\n";
	let profile = rows(text, ',');
	assert_eq!((profile.rows, profile.ragged), (4, 0));
	let kinds: Vec<&str> = profile.columns.iter().map(Column::kind).collect();
	assert_eq!(kinds, ["text", "integer", "float", "boolean", "text"]);
	let units = &profile.columns[1];
	assert_eq!(units.nulls, 1);
	assert_eq!((units.int_min, units.int_max), (Some(0), Some(10)));
	let price = &profile.columns[2];
	assert_eq!(price.nulls, 0);
	assert_eq!(range(price), ("-2".into(), "3".into(), "1.1875".into()));
	assert_eq!(price.values.len(), 4);
	// A quoted comma is part of the cell, not a separator.
	assert_eq!(profile.columns[4].name, "note, with comma");
	assert_eq!(profile.columns[4].values["quoted, cell"], 1);
	assert_eq!(
		top_values(&profile.columns[0]),
		"north=2 east, west=1 south=1"
	);
	assert_eq!(top_values(price), "", "a float column has no top values");
}

#[test]
fn the_delimiter_is_sniffed_from_consistent_splits() {
	let tsv = "name\tnote\tunits\na\t\"x, y\"\t1\nb\tplain, with comma\t2\n";
	assert_eq!(sniff_delimiter(tsv), '\t');
	assert_eq!(sniff_delimiter("a;b;c\n1;2;3\n4;5;6\n"), ';');
	assert_eq!(sniff_delimiter("a|b|c\n1|2|3\n"), '|');
	assert_eq!(sniff_delimiter("a,b,c\n1,2,3\n"), ',');
	// Nothing splits every line the same way: the most frequent separator wins.
	assert_eq!(sniff_delimiter("a,b,c\n1,2\nx,y,z,w\n"), ',');
	// Two that split every line: the finer one is the delimiter.
	assert_eq!(sniff_delimiter("a,b\tc\td\n1,2\t3\t4\n"), '\t');
	// A comma inside quotes is not a split.
	assert_eq!(sniff_delimiter("\"a,b\",c\nd,e\n"), ',');
	assert_eq!(sniff_delimiter(""), ',');
}

#[test]
fn ragged_rows_are_counted_and_only_lineup_fields_profiled() {
	let text = "id,note\n1,ok\n2\n3,\n4,a very long piece of text that is not a number\n";
	let profile = rows(text, ',');
	assert_eq!((profile.rows, profile.ragged), (4, 1));
	assert_eq!(profile.columns[1].nulls, 1);
	assert_eq!(profile.columns[1].kind(), "text");
	assert!(render(&profile, "x.csv", 24_000).contains("counted as ragged"));
}

#[test]
fn headers_get_usable_names() {
	let profile = rows("\u{feff}name,,name,x\n1,2,3,4\n", ',');
	let names: Vec<&str> = profile.columns.iter().map(|c| c.name.as_str()).collect();
	assert_eq!(names, ["name", "col_2", "name_2", "x"]);
}

#[test]
fn past_max_rows_rows_are_only_counted() {
	let profile = profile_csv("n\n1\n2\n3\n4\n", ',', 2).expect("profile parses");
	assert_eq!((profile.rows, profile.rows_profiled), (4, 2));
	assert_eq!(profile.columns[0].int_max, Some(2));
	let rendered = render(&profile, "n.csv", 24_000);
	assert!(rendered.starts_with(
		"csv_profile: file=n.csv rows=4 columns=1 delimiter=',' ragged_rows=0 profiled_rows=2\n"
	));
	assert!(rendered.contains("the statistics cover the first 2 of 4 rows"));
}

#[test]
fn the_output_is_capped_and_names_the_columns_it_left_out() {
	let mut text = String::from("a,b,c\n");
	for i in 0..50 {
		text.push_str(&format!("{i},{},{i}\n", "word".repeat(20)));
	}
	let rendered = render(&rows(&text, ','), "wide.csv", 400);
	assert!(rendered.chars().count() < 600, "{rendered}");
	assert!(rendered.contains("more column(s), first 12 by number: a, b, c"));
}

#[test]
fn empty_wide_and_malformed_inputs_are_refused() {
	assert!(profile_csv("", ',', 10).is_err());
	assert!(profile_csv("only a header\n", ',', 10).is_ok());
	let wide = vec!["x"; MAX_COLUMNS + 1].join(",");
	assert!(profile_csv(&wide, ',', 10).is_err());
	assert_eq!(delimiter_from("TAB").unwrap(), '\t');
	assert_eq!(delimiter_from(";").unwrap(), ';');
	assert!(delimiter_from("/").is_err());
}

#[test]
fn distinct_values_are_capped_and_then_only_counted() {
	let mut text = String::from("id\n");
	for i in 0..(DISTINCT_CAP + 5) {
		text.push_str(&format!("v{i}\n"));
	}
	let profile = profile_csv(&text, ',', 5_000).expect("profile parses");
	assert!(profile.columns[0].overflow);
	assert_eq!(top_values(&profile.columns[0]), "");
	assert!(render(&profile, "ids.csv", 24_000).contains(&format!(">{}", DISTINCT_CAP)));
}

#[test]
fn profiles_a_file_in_the_workspace_end_to_end() {
	let out = futures::executor::block_on(csv_profile_exec(CsvProfileArgs {
		file: "tests/fixtures/sales.csv".to_string(),
		delimiter: None,
		max_rows: None,
		max_chars: None,
	}))
	.expect("the fixture profiles");
	println!("{out}");
	assert!(out.starts_with(
			"csv_profile: file=tests/fixtures/sales.csv rows=4 columns=6 delimiter=',' ragged_rows=0 profiled_rows=4\n"
		));
	assert!(out.contains("integer"));
	assert!(out.contains("boolean"));
	assert!(out.contains("price error"));

	let outside = futures::executor::block_on(csv_profile_exec(CsvProfileArgs {
		file: "/etc/hosts".to_string(),
		delimiter: None,
		max_rows: None,
		max_chars: None,
	}))
	.expect_err("a path outside the workspace is refused");
	assert!(outside.to_string().len() < 400);
}

#[test]
fn numbers_print_only_the_digits_they_need() {
	assert_eq!(number(241.37), "241.37");
	assert_eq!(number(100.0), "100");
	assert_eq!(number(-0.00001), "0");
	assert_eq!(number(0.5), "0.5");
}
