//! AST-aware Rust syntax inspection, signature extraction, call-site analysis, and validation (`ast_query`).

use core::result::Result;

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};
use syn::{Item, visit::Visit};

use super::workspace::{
	MAX_TOOL_FILE_BYTES, display_relative, read_bounded_utf8, resolve_workspace_path,
};
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AstQueryArgs {
	#[serde(default)]
	pub file: Option<String>,
	#[serde(default)]
	pub code: Option<String>,
	#[serde(default)]
	pub item: Option<String>,
	#[serde(default)]
	pub mode: Option<String>,
}

pub struct AstQuery;

impl rig::tool::Tool for AstQuery {
	const NAME: &'static str = "ast_query";
	type Error = ToolExecutionError;
	type Args = AstQueryArgs;
	type Output = String;

	fn description(&self) -> String {
		"Rust AST query powered by `syn`. Extracts signatures ('signatures'), items ('item'), trait impls ('impls'), call sites ('calls'), or validates syntax ('validate').".to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"properties": {
				"file": {
					"type": "string",
					"description": "Workspace-relative Rust file path"
				},
				"code": {
					"type": "string",
					"description": "Optional inline Rust code snippet to parse/validate"
				},
				"item": {
					"type": "string",
					"description": "Optional item or method name (e.g. 'Config', 'Type::method')"
				},
				"mode": {
					"type": "string",
					"enum": ["signatures", "item", "impls", "calls", "validate"],
					"description": "Query mode (default: 'signatures' or 'item')"
				}
			}
		})
	}

	async fn call(
		&self,
		_ctx: &mut rig::tool::ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		ast_query_exec(args)
	}
}

pub(super) fn ast_query_exec(args: AstQueryArgs) -> Result<String, ToolExecutionError> {
	let (source_text, label) = if let Some(code) = args.code {
		(code, "<inline code>".to_string())
	} else if let Some(file_rel) = &args.file {
		let path = resolve_workspace_path(file_rel)?;
		let text = read_bounded_utf8(&path, MAX_TOOL_FILE_BYTES)?;
		let lbl = display_relative(&path);
		(text, lbl)
	} else {
		return Err(ToolExecutionError::other(
			"either `file` or `code` must be provided",
		));
	};

	let mode = args.mode.as_deref().unwrap_or(if args.item.is_some() {
		"item"
	} else {
		"signatures"
	});

	match mode {
		"validate" => validate_syntax(&source_text, &label),
		"signatures" => extract_signatures(&source_text, &label, args.item.as_deref()),
		"item" => {
			let target = args.item.as_deref().ok_or_else(|| {
				ToolExecutionError::other("`item` name is required when `mode: 'item'`")
			})?;
			extract_item(&source_text, &label, target)
		}
		"impls" => extract_impls(&source_text, &label, args.item.as_deref()),
		"calls" => {
			let target = args.item.as_deref().ok_or_else(|| {
				ToolExecutionError::other(
					"`item` name (target function/method) is required when `mode: 'calls'`",
				)
			})?;
			find_call_sites(&source_text, &label, target)
		}
		other => Err(ToolExecutionError::other(format!(
			"unknown query mode '{other}'; supported: 'signatures', 'item', 'impls', 'calls', 'validate'"
		))),
	}
}

fn parse_resilient_file(source: &str, label: &str) -> Result<syn::File, ToolExecutionError> {
	match syn::parse_file(source) {
		Ok(f) => Ok(f),
		Err(file_err) => {
			// If file parsing failed, attempt parsing as a single Item (e.g. an isolated snippet)
			if let Ok(single_item) = syn::parse_str::<syn::Item>(source) {
				return Ok(syn::File {
					shebang: None,
					attrs: Vec::new(),
					items: vec![single_item],
				});
			}
			Err(ToolExecutionError::other(format!(
				"failed to parse '{label}': {file_err}"
			)))
		}
	}
}

fn validate_syntax(source: &str, label: &str) -> Result<String, ToolExecutionError> {
	match syn::parse_file(source) {
		Ok(parsed) => Ok(format!(
			"ast_query: syntax valid ✓ in {label} (parsed {} top-level items)",
			parsed.items.len()
		)),
		Err(e) => {
			if let Ok(single_item) = syn::parse_str::<syn::Item>(source) {
				let ident = match &single_item {
					Item::Fn(f) => f.sig.ident.to_string(),
					Item::Struct(s) => s.ident.to_string(),
					Item::Enum(e) => e.ident.to_string(),
					Item::Trait(t) => t.ident.to_string(),
					Item::Type(t) => t.ident.to_string(),
					Item::Impl(_) => "impl".to_string(),
					_ => "item".to_string(),
				};
				return Ok(format!(
					"ast_query: syntax valid ✓ in {label} (parsed single item: {ident})"
				));
			}
			if syn::parse_str::<syn::Block>(source).is_ok() {
				return Ok(format!(
					"ast_query: syntax valid ✓ in {label} (parsed statement block)"
				));
			}
			if syn::parse_str::<syn::Expr>(source).is_ok() {
				return Ok(format!(
					"ast_query: syntax valid ✓ in {label} (parsed Rust expression)"
				));
			}
			Ok(format!("ast_query: syntax error in {label}:\n{e}"))
		}
	}
}

fn extract_signatures(
	source: &str,
	label: &str,
	item_filter: Option<&str>,
) -> Result<String, ToolExecutionError> {
	let file = parse_resilient_file(source, label)?;

	let mut out = Vec::new();
	out.push(format!("ast_query: signatures in {label}:"));

	collect_signatures_recursive(&file.items, item_filter, 0, &mut out);

	if out.len() == 1 {
		return Ok(format!(
			"ast_query: 0 items found in {label} matching filter"
		));
	}

	Ok(out.join("\n\n"))
}

fn collect_signatures_recursive(
	items: &[Item],
	filter: Option<&str>,
	depth: usize,
	out: &mut Vec<String>,
) {
	let pad = "  ".repeat(depth);
	for item in items {
		match item {
			Item::Mod(m) => {
				if let Some((_, ref inner_items)) = m.content {
					let vis = format_vis(&m.vis);
					let name = &m.ident;
					out.push(format!("{pad}{vis}mod {name} {{ ... }}"));
					collect_signatures_recursive(inner_items, filter, depth + 1, out);
				} else {
					let vis = format_vis(&m.vis);
					let name = &m.ident;
					out.push(format!("{pad}{vis}mod {name};"));
				}
			}
			Item::Impl(im) => {
				let self_ty = format_type(&im.self_ty);
				if filter.is_some_and(|f| !self_ty.contains(f)) {
					continue;
				}
				let generics_str = format_generics(&im.generics);
				let trait_str = im.trait_.as_ref().map(|(_, p, _)| format_path(p));
				let header = match trait_str {
					Some(tr) => format!("{pad}impl{generics_str} {tr} for {self_ty}"),
					None => format!("{pad}impl{generics_str} {self_ty}"),
				};
				let mut method_sigs = Vec::new();
				for impl_item in &im.items {
					if let syn::ImplItem::Fn(m) = impl_item {
						let vis = format_vis(&m.vis);
						let sig = format_signature(&m.sig);
						method_sigs.push(format!("{pad}  {vis}{sig};"));
					}
				}
				if !method_sigs.is_empty() {
					out.push(format!("{header} {{\n{}\n{pad}}}", method_sigs.join("\n")));
				}
			}
			_ => {
				if let Some(sig) = format_item_signature(item, filter) {
					if depth == 0 {
						out.push(sig);
					} else {
						let indented = sig
							.lines()
							.map(|l| format!("{pad}{l}"))
							.collect::<Vec<_>>()
							.join("\n");
						out.push(indented);
					}
				}
			}
		}
	}
}

fn extract_item(
	source: &str,
	label: &str,
	target: &str,
) -> Result<String, ToolExecutionError> {
	let file = parse_resilient_file(source, label)?;

	let clean_target = target.trim();

	// Check if target is querying an impl block: e.g. "impl Trait for Type" or "Trait for Type"
	let is_impl_query = clean_target.starts_with("impl ") || clean_target.contains(" for ");

	let (container_q, member_q) = if is_impl_query {
		(None, clean_target)
	} else if let Some((c, m)) = clean_target.split_once("::") {
		(Some(c.trim()), m.trim())
	} else {
		(None, clean_target)
	};

	let mut matched = Vec::new();

	for item in &file.items {
		match item {
			Item::Fn(f) if f.sig.ident == member_q && container_q.is_none() => {
				matched.push(format_syn_item(item));
			}
			Item::Struct(s) if s.ident == member_q && container_q.is_none() => {
				matched.push(format_syn_item(item));
			}
			Item::Enum(e) if e.ident == member_q && container_q.is_none() => {
				matched.push(format_syn_item(item));
			}
			Item::Trait(t) if t.ident == member_q && container_q.is_none() => {
				matched.push(format_syn_item(item));
			}
			Item::Type(t) if t.ident == member_q && container_q.is_none() => {
				matched.push(format_syn_item(item));
			}
			Item::Const(c) if c.ident == member_q && container_q.is_none() => {
				matched.push(format_syn_item(item));
			}
			Item::Static(st) if st.ident == member_q && container_q.is_none() => {
				matched.push(format_syn_item(item));
			}
			Item::Impl(im) => {
				let self_ty_str = format_type(&im.self_ty);
				let trait_str = im.trait_.as_ref().map(|(_, p, _)| format_path(p));

				// Check full impl block match
				if is_impl_query {
					let full_impl_header = match &trait_str {
						Some(tr) => format!("{tr} for {self_ty_str}"),
						None => self_ty_str.clone(),
					};
					let q_clean = clean_target.trim_start_matches("impl ").trim();
					if full_impl_header.contains(q_clean) || self_ty_str.contains(q_clean) {
						matched.push(format_syn_item(item));
						continue;
					}
				}

				let matches_container = container_q.is_some_and(|c| {
					self_ty_str == c
						|| self_ty_str.ends_with(c)
						|| trait_str
							.as_deref()
							.is_some_and(|tr| tr == c || tr.ends_with(c))
				});

				if matches_container {
					for impl_item in &im.items {
						if let syn::ImplItem::Fn(method) = impl_item
							&& method.sig.ident == member_q
						{
							let scope_note = match &trait_str {
								Some(tr) => format!("// inside impl {tr} for {self_ty_str}"),
								None => format!("// inside impl {self_ty_str}"),
							};
							matched
								.push(format!("{scope_note}\n{}", format_impl_method(method)));
						}
					}
				} else if container_q.is_none()
					&& (self_ty_str == member_q || self_ty_str.ends_with(member_q))
				{
					matched.push(format_syn_item(item));
				}
			}
			_ => {}
		}
	}

	if matched.is_empty() {
		return Err(ToolExecutionError::other(format!(
			"item '{target}' not found in '{label}'"
		)));
	}

	Ok(matched.join("\n\n---\n\n"))
}

fn extract_impls(
	source: &str,
	label: &str,
	target_type: Option<&str>,
) -> Result<String, ToolExecutionError> {
	let file = parse_resilient_file(source, label)?;

	let mut blocks = Vec::new();

	for item in &file.items {
		if let Item::Impl(im) = item {
			let self_ty = format_type(&im.self_ty);
			if let Some(t) = target_type
				&& !self_ty.eq_ignore_ascii_case(t)
				&& !self_ty.ends_with(t)
			{
				continue;
			}

			let trait_str = im.trait_.as_ref().map(|(_, path, _)| format_path(path));
			let generics_str = format_generics(&im.generics);

			let header = match trait_str {
				Some(tr) => format!("impl{generics_str} {tr} for {self_ty}"),
				None => format!("impl{generics_str} {self_ty}"),
			};

			let mut methods = Vec::new();
			for impl_item in &im.items {
				match impl_item {
					syn::ImplItem::Fn(m) => {
						let vis = format_vis(&m.vis);
						let sig = format_signature(&m.sig);
						methods.push(format!("  {vis}{sig};"));
					}
					syn::ImplItem::Type(t) => {
						let ident = &t.ident;
						let ty = format_type(&t.ty);
						methods.push(format!("  type {ident} = {ty};"));
					}
					syn::ImplItem::Const(c) => {
						let ident = &c.ident;
						let ty = format_type(&c.ty);
						methods.push(format!("  const {ident}: {ty};"));
					}
					_ => {}
				}
			}

			blocks.push(format!("{header} {{\n{}\n}}", methods.join("\n")));
		}
	}

	if blocks.is_empty() {
		return Ok(format!("ast_query: 0 impl blocks found in {label}"));
	}

	Ok(format!(
		"ast_query: {} impl block(s) in {label}:\n\n{}",
		blocks.len(),
		blocks.join("\n\n")
	))
}

struct CallVisitor<'a> {
	target: &'a str,
	current_fn: Option<String>,
	calls: Vec<String>,
}

impl<'ast> Visit<'ast> for CallVisitor<'_> {
	fn visit_item_fn(&mut self, i: &'ast syn::ItemFn) {
		let prev = self.current_fn.replace(format!("fn {}", i.sig.ident));
		syn::visit::visit_item_fn(self, i);
		self.current_fn = prev;
	}

	fn visit_impl_item_fn(&mut self, i: &'ast syn::ImplItemFn) {
		let prev = self.current_fn.replace(format!("method {}", i.sig.ident));
		syn::visit::visit_impl_item_fn(self, i);
		self.current_fn = prev;
	}

	fn visit_expr_call(&mut self, i: &'ast syn::ExprCall) {
		if let syn::Expr::Path(p) = &*i.func {
			let ident_str = p
				.path
				.segments
				.last()
				.map(|s| s.ident.to_string())
				.unwrap_or_default();
			if ident_str == self.target {
				let caller = self.current_fn.as_deref().unwrap_or("<top-level>");
				let call_str = format_expr(&i.func);
				self.calls.push(format!(
					"  in {caller}: {call_str}(... [{} args])",
					i.args.len()
				));
			}
		}
		syn::visit::visit_expr_call(self, i);
	}

	fn visit_expr_method_call(&mut self, i: &'ast syn::ExprMethodCall) {
		if i.method == self.target {
			let caller = self.current_fn.as_deref().unwrap_or("<top-level>");
			let receiver = format_expr(&i.receiver);
			self.calls.push(format!(
				"  in {caller}: {receiver}.{}(... [{} args])",
				i.method,
				i.args.len()
			));
		}
		syn::visit::visit_expr_method_call(self, i);
	}
}

fn find_call_sites(
	source: &str,
	label: &str,
	target_name: &str,
) -> Result<String, ToolExecutionError> {
	let file = parse_resilient_file(source, label)?;

	let mut visitor = CallVisitor {
		target: target_name,
		current_fn: None,
		calls: Vec::new(),
	};
	visitor.visit_file(&file);

	if visitor.calls.is_empty() {
		return Ok(format!(
			"ast_query: 0 call sites found for '{target_name}' in {label}"
		));
	}

	Ok(format!(
		"ast_query: {} call site(s) for '{target_name}' in {label}:\n{}",
		visitor.calls.len(),
		visitor.calls.join("\n")
	))
}

// ── Formatting Helpers ────────────────────────────────────────────────────────

fn format_item_signature(item: &Item, filter: Option<&str>) -> Option<String> {
	match item {
		Item::Fn(f) => {
			if filter.is_some_and(|filt| !f.sig.ident.to_string().contains(filt)) {
				return None;
			}
			let vis = format_vis(&f.vis);
			let sig = format_signature(&f.sig);
			Some(format!("{vis}{sig};"))
		}
		Item::Struct(s) => {
			if filter.is_some_and(|filt| !s.ident.to_string().contains(filt)) {
				return None;
			}
			let vis = format_vis(&s.vis);
			let ident = &s.ident;
			let generics_str = format_generics(&s.generics);
			let fields_str = match &s.fields {
				syn::Fields::Named(named) => {
					let field_lines: Vec<String> = named
						.named
						.iter()
						.map(|fld| {
							let fvis = format_vis(&fld.vis);
							let fname = fld
								.ident
								.as_ref()
								.map(|id| id.to_string())
								.unwrap_or_default();
							let ftype = format_type(&fld.ty);
							format!("  {fvis}{fname}: {ftype},")
						})
						.collect();
					format!(" {{\n{}\n}}", field_lines.join("\n"))
				}
				syn::Fields::Unnamed(unnamed) => {
					let types: Vec<String> =
						unnamed.unnamed.iter().map(|f| format_type(&f.ty)).collect();
					format!("({});", types.join(", "))
				}
				syn::Fields::Unit => ";".to_string(),
			};
			Some(format!("{vis}struct {ident}{generics_str}{fields_str}"))
		}
		Item::Enum(e) => {
			if filter.is_some_and(|filt| !e.ident.to_string().contains(filt)) {
				return None;
			}
			let vis = format_vis(&e.vis);
			let ident = &e.ident;
			let generics_str = format_generics(&e.generics);
			let variants: Vec<String> = e
				.variants
				.iter()
				.map(|v| {
					let vname = &v.ident;
					match &v.fields {
						syn::Fields::Unit => format!("  {vname},"),
						syn::Fields::Unnamed(unnamed) => {
							let types: Vec<String> =
								unnamed.unnamed.iter().map(|f| format_type(&f.ty)).collect();
							format!("  {vname}({}),", types.join(", "))
						}
						syn::Fields::Named(named) => {
							let f_strs: Vec<String> = named
								.named
								.iter()
								.map(|fld| {
									let fname = fld
										.ident
										.as_ref()
										.map(|id| id.to_string())
										.unwrap_or_default();
									format!("{fname}: {}", format_type(&fld.ty))
								})
								.collect();
							format!("  {vname} {{ {} }},", f_strs.join(", "))
						}
					}
				})
				.collect();
			Some(format!(
				"{vis}enum {ident}{generics_str} {{\n{}\n}}",
				variants.join("\n")
			))
		}
		Item::Trait(t) => {
			if filter.is_some_and(|filt| !t.ident.to_string().contains(filt)) {
				return None;
			}
			let vis = format_vis(&t.vis);
			let ident = &t.ident;
			let generics_str = format_generics(&t.generics);
			let items: Vec<String> = t
				.items
				.iter()
				.filter_map(|it| match it {
					syn::TraitItem::Fn(m) => Some(format!("  {};", format_signature(&m.sig))),
					syn::TraitItem::Type(ty) => Some(format!("  type {};", ty.ident)),
					syn::TraitItem::Const(c) => {
						Some(format!("  const {}: {};", c.ident, format_type(&c.ty)))
					}
					_ => None,
				})
				.collect();
			Some(format!(
				"{vis}trait {ident}{generics_str} {{\n{}\n}}",
				items.join("\n")
			))
		}
		Item::Type(t) => {
			if filter.is_some_and(|filt| !t.ident.to_string().contains(filt)) {
				return None;
			}
			let vis = format_vis(&t.vis);
			let ident = &t.ident;
			let generics_str = format_generics(&t.generics);
			let ty = format_type(&t.ty);
			Some(format!("{vis}type {ident}{generics_str} = {ty};"))
		}
		Item::Const(c) => {
			if filter.is_some_and(|filt| !c.ident.to_string().contains(filt)) {
				return None;
			}
			let vis = format_vis(&c.vis);
			let ident = &c.ident;
			let ty = format_type(&c.ty);
			Some(format!("{vis}const {ident}: {ty};"))
		}
		Item::Static(st) => {
			if filter.is_some_and(|filt| !st.ident.to_string().contains(filt)) {
				return None;
			}
			let vis = format_vis(&st.vis);
			let ident = &st.ident;
			let ty = format_type(&st.ty);
			let mut_str = if matches!(st.mutability, syn::StaticMutability::Mut(_)) {
				"mut "
			} else {
				""
			};
			Some(format!("{vis}static {mut_str}{ident}: {ty};"))
		}
		_ => None,
	}
}

fn format_vis(vis: &syn::Visibility) -> String {
	match vis {
		syn::Visibility::Public(_) => "pub ".to_string(),
		syn::Visibility::Restricted(r) => {
			let path = format_path(&r.path);
			format!("pub({path}) ")
		}
		syn::Visibility::Inherited => String::new(),
	}
}

fn format_generics(generics: &syn::Generics) -> String {
	let mut out = String::new();
	let params: Vec<String> = generics
		.params
		.iter()
		.map(|p| match p {
			syn::GenericParam::Type(tp) => {
				let mut s = tp.ident.to_string();
				if !tp.bounds.is_empty() {
					let bounds: Vec<String> =
						tp.bounds.iter().map(format_type_param_bound).collect();
					s.push_str(": ");
					s.push_str(&bounds.join(" + "));
				}
				s
			}
			syn::GenericParam::Lifetime(lt) => {
				let mut s = format!("'{}", lt.lifetime.ident);
				if !lt.bounds.is_empty() {
					let bounds: Vec<String> =
						lt.bounds.iter().map(|b| format!("'{b}")).collect();
					s.push_str(": ");
					s.push_str(&bounds.join(" + "));
				}
				s
			}
			syn::GenericParam::Const(cp) => {
				format!("const {}: {}", cp.ident, format_type(&cp.ty))
			}
		})
		.collect();

	if !params.is_empty() {
		out.push('<');
		out.push_str(&params.join(", "));
		out.push('>');
	}
	out
}

fn format_type_param_bound(bound: &syn::TypeParamBound) -> String {
	match bound {
		syn::TypeParamBound::Trait(tb) => format_path(&tb.path),
		syn::TypeParamBound::Lifetime(lt) => format!("'{}", lt.ident),
		_ => "<bound>".to_string(),
	}
}

fn format_signature(sig: &syn::Signature) -> String {
	let mut out = String::new();
	if sig.constness.is_some() {
		out.push_str("const ");
	}
	if sig.asyncness.is_some() {
		out.push_str("async ");
	}
	if sig.unsafety.is_some() {
		out.push_str("unsafe ");
	}
	out.push_str("fn ");
	out.push_str(&sig.ident.to_string());

	let generics_str = format_generics(&sig.generics);
	out.push_str(&generics_str);

	let inputs: Vec<String> = sig.inputs.iter().map(format_fn_arg).collect();
	out.push('(');
	out.push_str(&inputs.join(", "));
	out.push(')');

	match &sig.output {
		syn::ReturnType::Default => {}
		syn::ReturnType::Type(_, ty) => {
			out.push_str(" -> ");
			out.push_str(&format_type(ty));
		}
	}
	out
}

fn format_fn_arg(arg: &syn::FnArg) -> String {
	match arg {
		syn::FnArg::Receiver(r) => {
			let mut s = String::new();
			if r.reference.is_some() {
				s.push('&');
			}
			if r.mutability.is_some() {
				s.push_str("mut ");
			}
			s.push_str("self");
			s
		}
		syn::FnArg::Typed(pat_type) => {
			let pat_str = format_pat(&pat_type.pat);
			let ty_str = format_type(&pat_type.ty);
			format!("{pat_str}: {ty_str}")
		}
	}
}

fn format_pat(pat: &syn::Pat) -> String {
	match pat {
		syn::Pat::Ident(id) => {
			let mut s = String::new();
			if id.mutability.is_some() {
				s.push_str("mut ");
			}
			s.push_str(&id.ident.to_string());
			s
		}
		syn::Pat::Wild(_) => "_".to_string(),
		_ => "<pat>".to_string(),
	}
}

fn format_type(ty: &syn::Type) -> String {
	match ty {
		syn::Type::Path(p) => format_path(&p.path),
		syn::Type::Reference(r) => {
			let mut s = String::from("&");
			if let Some(lt) = &r.lifetime {
				s.push_str(&lt.ident.to_string());
				s.push(' ');
			}
			if r.mutability.is_some() {
				s.push_str("mut ");
			}
			s.push_str(&format_type(&r.elem));
			s
		}
		syn::Type::Slice(sl) => format!("[{}]", format_type(&sl.elem)),
		syn::Type::Array(arr) => format!("[{}; <len>]", format_type(&arr.elem)),
		syn::Type::Tuple(tup) => {
			let elems: Vec<String> = tup.elems.iter().map(format_type).collect();
			format!("({})", elems.join(", "))
		}
		syn::Type::ImplTrait(it) => {
			let bounds: Vec<String> = it.bounds.iter().map(format_type_param_bound).collect();
			format!("impl {}", bounds.join(" + "))
		}
		syn::Type::TraitObject(to) => {
			let bounds: Vec<String> = to.bounds.iter().map(format_type_param_bound).collect();
			format!("dyn {}", bounds.join(" + "))
		}
		syn::Type::BareFn(bf) => {
			let inputs: Vec<String> = bf.inputs.iter().map(|i| format_type(&i.ty)).collect();
			let out = match &bf.output {
				syn::ReturnType::Default => String::new(),
				syn::ReturnType::Type(_, ty) => format!(" -> {}", format_type(ty)),
			};
			format!("fn({}){out}", inputs.join(", "))
		}
		syn::Type::Paren(p) => format!("({})", format_type(&p.elem)),
		syn::Type::Never(_) => "!".to_string(),
		syn::Type::Infer(_) => "_".to_string(),
		_ => "<type>".to_string(),
	}
}

fn format_path(path: &syn::Path) -> String {
	let segs: Vec<String> = path
		.segments
		.iter()
		.map(|s| {
			let mut seg = s.ident.to_string();
			if let syn::PathArguments::AngleBracketed(ab) = &s.arguments {
				let args: Vec<String> = ab
					.args
					.iter()
					.filter_map(|a| match a {
						syn::GenericArgument::Type(t) => Some(format_type(t)),
						syn::GenericArgument::Lifetime(lt) => Some(format!("'{}", lt.ident)),
						_ => None,
					})
					.collect();
				if !args.is_empty() {
					seg.push('<');
					seg.push_str(&args.join(", "));
					seg.push('>');
				}
			}
			seg
		})
		.collect();
	segs.join("::")
}

fn format_expr(expr: &syn::Expr) -> String {
	match expr {
		syn::Expr::Path(p) => format_path(&p.path),
		syn::Expr::Field(f) => format!(
			"{}.{}",
			format_expr(&f.base),
			match &f.member {
				syn::Member::Named(id) => id.to_string(),
				syn::Member::Unnamed(idx) => idx.index.to_string(),
			}
		),
		_ => "<expr>".to_string(),
	}
}

fn format_impl_method(m: &syn::ImplItemFn) -> String {
	let vis = format_vis(&m.vis);
	let sig = format_signature(&m.sig);
	format!("{vis}{sig} {{ /* body */ }}")
}

fn format_syn_item(item: &Item) -> String {
	match item {
		Item::Fn(f) => {
			let vis = format_vis(&f.vis);
			let sig = format_signature(&f.sig);
			format!("{vis}{sig} {{ /* ... */ }}")
		}
		Item::Struct(_) => format_item_signature(item, None).unwrap_or_default(),
		Item::Enum(_) => format_item_signature(item, None).unwrap_or_default(),
		Item::Trait(_) => format_item_signature(item, None).unwrap_or_default(),
		Item::Type(_) => format_item_signature(item, None).unwrap_or_default(),
		Item::Const(_) => format_item_signature(item, None).unwrap_or_default(),
		Item::Static(_) => format_item_signature(item, None).unwrap_or_default(),
		Item::Impl(im) => {
			let self_ty = format_type(&im.self_ty);
			let generics_str = format_generics(&im.generics);
			let trait_str = im.trait_.as_ref().map(|(_, path, _)| format_path(path));
			let header = match trait_str {
				Some(tr) => format!("impl{generics_str} {tr} for {self_ty}"),
				None => format!("impl{generics_str} {self_ty}"),
			};
			let methods: Vec<String> = im
				.items
				.iter()
				.filter_map(|it| match it {
					syn::ImplItem::Fn(m) => Some(format!("  {};", format_signature(&m.sig))),
					syn::ImplItem::Type(t) => {
						Some(format!("  type {} = {};", t.ident, format_type(&t.ty)))
					}
					syn::ImplItem::Const(c) => {
						Some(format!("  const {}: {};", c.ident, format_type(&c.ty)))
					}
					_ => None,
				})
				.collect();
			format!("{header} {{\n{}\n}}", methods.join("\n"))
		}
		_ => "<item>".to_string(),
	}
}

#[cfg(test)]
mod tests {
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
}
