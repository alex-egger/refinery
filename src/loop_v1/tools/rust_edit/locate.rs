//! `item` selector parsing and exact source-span location of top-level items and
//! inherent-impl methods.

use rig::tool::ToolExecutionError;
use syn::Item;

use super::lex::scan_items;
use super::validate::is_rust_ident;

// ── selection ─────────────────────────────────────────────────────────────────

/// Parsed `item` selector: a top-level item name or `Type::method` inherent-impl pair.
#[derive(Debug, Clone)]
pub(super) enum ItemSel<'a> {
	Top(&'a str),
	Method { ty: &'a str, method: &'a str },
}

impl<'a> ItemSel<'a> {
	pub(super) fn parse(raw: &'a str) -> Result<Self, ToolExecutionError> {
		let s = raw.trim();
		if let Some((ty, method)) = s.split_once("::") {
			let (ty, method) = (ty.trim(), method.trim());
			if !is_rust_ident(ty) || !is_rust_ident(method) {
				return Err(ToolExecutionError::other(format!(
					"invalid `item` selector '{s}': expected `Type::method` with plain identifiers"
				)));
			}
			return Ok(Self::Method { ty, method });
		}
		if !is_rust_ident(s) {
			return Err(ToolExecutionError::other(format!(
				"invalid `item` selector '{s}': expected a top-level item name or `Type::method`"
			)));
		}
		Ok(Self::Top(s))
	}
}

/// A uniquely located item with its exact source byte span.
#[derive(Debug, Clone)]
pub(super) struct LocatedItem {
	pub(super) start: usize,
	pub(super) end: usize,
	/// Outermost brace pair inside the item (e.g. fn/mod/impl body), if any.
	pub(super) braces: Option<(usize, usize)>,
	/// Human label, e.g. "struct `Widget`" or "method `Widget::new`".
	pub(super) label: String,
}

pub(super) fn locate_item(source: &str, sel: &ItemSel) -> Result<LocatedItem, ToolExecutionError> {
	match sel {
		ItemSel::Top(name) => locate_top_item(source, name),
		ItemSel::Method { ty, method } => locate_inherent_method(source, ty, method),
	}
}

/// Locate a function/method item (rejecting non-fn selections).
pub(super) fn locate_fn(source: &str, sel: &ItemSel) -> Result<LocatedItem, ToolExecutionError> {
	let located = locate_item(source, sel)?;
	match parse_item_span(&source[located.start..located.end]) {
		Some(Item::Fn(_)) => Ok(located),
		Some(other) => Err(ToolExecutionError::other(format!(
			"{} is a {} — `change_signature` edits function/method signatures only",
			located.label,
			item_kind(&other)
		))),
		None => Err(ToolExecutionError::other(format!(
			"{} does not re-parse as a Rust item; refusing to edit",
			located.label
		))),
	}
}

fn locate_top_item(source: &str, name: &str) -> Result<LocatedItem, ToolExecutionError> {
	let mut matches: Vec<LocatedItem> = Vec::new();
	for it in scan_items(source) {
		let text = &source[it.start..it.end];
		if let Some(item) = parse_item_span(text)
			&& item_name(&item).as_deref() == Some(name)
		{
			matches.push(LocatedItem {
				start: it.start,
				end: it.end,
				braces: it.braces,
				label: format!("{} `{name}`", item_kind(&item)),
			});
		}
	}
	match matches.len() {
		0 => Err(ToolExecutionError::other(format!(
			"no top-level item named `{name}` found in the file"
		))),
		1 => Ok(matches.swap_remove(0)),
		n => Err(ToolExecutionError::other(format!(
			"ambiguous `item` `{name}`: {n} top-level matches ({})",
			matches
				.iter()
				.map(|m| m.label.clone())
				.collect::<Vec<_>>()
				.join(", ")
		))),
	}
}

fn locate_inherent_method(
	source: &str,
	ty: &str,
	method: &str,
) -> Result<LocatedItem, ToolExecutionError> {
	let mut matches: Vec<LocatedItem> = Vec::new();
	for it in scan_items(source) {
		let text = &source[it.start..it.end];
		let Some(Item::Impl(im)) = parse_item_span(text) else {
			continue;
		};
		if im.trait_.is_some() || inherent_self_type_name(&im).as_deref() != Some(ty) {
			continue;
		}
		let Some((open, close)) = it.braces else {
			continue;
		};
		let base = open + 1;
		let interior = &source[base..close];
		for mit in scan_items(interior) {
			if let Ok(Item::Fn(f)) = parse_item_span(&interior[mit.start..mit.end])
				&& f.sig.ident == method
			{
				matches.push(LocatedItem {
					start: base + mit.start,
					end: base + mit.end,
					braces: mit.braces.map(|(o, c)| (base + o, base + c)),
					label: format!("method `{ty}::{method}`"),
				});
			}
		}
	}
	match matches.len() {
		0 => Err(ToolExecutionError::other(format!(
			"no inherent-impl method `{ty}::{method}` found (trait impls and trait \
			definitions are not editable by this operation)"
		))),
		1 => Ok(matches.swap_remove(0)),
		n => Err(ToolExecutionError::other(format!(
			"ambiguous `item` `{ty}::{method}`: {n} matches across inherent impl blocks"
		))),
	}
}

/// All inherent (non-trait) `impl` blocks whose self type ends in `ty`.
pub(super) fn inherent_impls_for(source: &str, ty: &str) -> Vec<LocatedItem> {
	let mut out = Vec::new();
	for it in scan_items(source) {
		let text = &source[it.start..it.end];
		if let Some(Item::Impl(im)) = parse_item_span(text)
			&& im.trait_.is_none()
			&& inherent_self_type_name(&im).as_deref() == Some(ty)
		{
			out.push(LocatedItem {
				start: it.start,
				end: it.end,
				braces: it.braces,
				label: format!("impl `{ty}`"),
			});
		}
	}
	out
}

/// Last path segment of an inherent impl's self type (e.g. `Widget` for `impl Widget`).
fn inherent_self_type_name(im: &syn::ItemImpl) -> Option<String> {
	match im.self_ty.as_ref() {
		syn::Type::Path(tp) if tp.qself.is_none() => {
			tp.path.segments.last().map(|s| s.ident.to_string())
		}
		_ => None,
	}
}

pub(super) fn parse_item_span(text: &str) -> Option<Item> {
	syn::parse_str::<Item>(text).ok()
}

/// Declared name of a top-level item (None for `use`/`impl`/`extern` blocks/verbatim).
fn item_name(item: &Item) -> Option<String> {
	Some(match item {
		Item::Fn(f) => f.sig.ident.to_string(),
		Item::Struct(s) => s.ident.to_string(),
		Item::Enum(e) => e.ident.to_string(),
		Item::Union(u) => u.ident.to_string(),
		Item::Trait(t) => t.ident.to_string(),
		Item::TraitAlias(t) => t.ident.to_string(),
		Item::Type(t) => t.ident.to_string(),
		Item::Mod(m) => m.ident.to_string(),
		Item::Const(c) => c.ident.to_string(),
		Item::Static(s) => s.ident.to_string(),
		Item::ExternCrate(e) => e.ident.to_string(),
		_ => return None,
	})
}

fn item_kind(item: &Item) -> &'static str {
	match item {
		Item::Fn(_) => "fn",
		Item::Struct(_) => "struct",
		Item::Enum(_) => "enum",
		Item::Union(_) => "union",
		Item::Trait(_) => "trait",
		Item::TraitAlias(_) => "trait alias",
		Item::Type(_) => "type alias",
		Item::Mod(_) => "mod",
		Item::Const(_) => "const",
		Item::Static(_) => "static",
		Item::Use(_) => "use",
		Item::Impl(_) => "impl",
		Item::ForeignMod(_) => "extern block",
		Item::ExternCrate(_) => "extern crate",
		_ => "item",
	}
}
