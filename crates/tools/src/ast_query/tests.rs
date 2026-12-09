use super::*;

#[test]
fn validate_syntax_supports_items_blocks_and_expressions() {
	let item_code = "pub fn add(a: i32, b: i32) -> i32 { a + b }";
	let res = validate_syntax(item_code, "inline").unwrap();
	assert!(res.contains("syntax valid ✓"));
	assert!(res.contains("1 top-level items"));

	let block_code = "{ let x = 42; x * 2 }";
	let res_block = validate_syntax(block_code, "inline").unwrap();
	assert!(res_block.contains("statement block"));

	let expr_code = "x.iter().map(|n| n + 1).collect::<Vec<_>>()";
	let res_expr = validate_syntax(expr_code, "inline").unwrap();
	assert!(res_expr.contains("Rust expression"));

	let invalid_code = "fn bad( {";
	let res_err = validate_syntax(invalid_code, "inline").unwrap();
	assert!(res_err.contains("syntax error"));
}

#[test]
fn extract_signatures_cleanly() {
	let code = "\
pub struct Point { pub x: f64, pub y: f64 }
impl Point {
    pub fn new(x: f64, y: f64) -> Self { Self { x, y } }
    pub fn origin() -> Self { Self::new(0.0, 0.0) }
}";
	let res = extract_signatures(code, "test", None).unwrap();
	assert!(res.contains("struct Point"));
	assert!(res.contains("fn new(x: f64, y: f64) -> Self;"));
	assert!(res.contains("fn origin() -> Self;"));
}
