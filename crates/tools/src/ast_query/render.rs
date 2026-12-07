//! The syn items as the answers show them: signatures, items and impl blocks as text.

use syn::Item;

pub(super) fn format_item_signature(item: &Item, filter: Option<&str>) -> Option<String> {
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

pub(super) fn format_vis(vis: &syn::Visibility) -> String {
	match vis {
		syn::Visibility::Public(_) => "pub ".to_string(),
		syn::Visibility::Restricted(r) => {
			let path = format_path(&r.path);
			format!("pub({path}) ")
		}
		syn::Visibility::Inherited => String::new(),
	}
}

pub(super) fn format_generics(generics: &syn::Generics) -> String {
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

pub(super) fn format_signature(sig: &syn::Signature) -> String {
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

pub(super) fn format_type(ty: &syn::Type) -> String {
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

pub(super) fn format_path(path: &syn::Path) -> String {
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

pub(super) fn format_expr(expr: &syn::Expr) -> String {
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

pub(super) fn format_impl_method(m: &syn::ImplItemFn) -> String {
	let vis = format_vis(&m.vis);
	let sig = format_signature(&m.sig);
	format!("{vis}{sig} {{ /* body */ }}")
}

pub(super) fn format_syn_item(item: &Item) -> String {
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
