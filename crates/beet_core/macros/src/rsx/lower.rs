//! Lowering from the [`ast`](super::ast) to a [`Bundle`] token stream.
//!
//! Lowering rules:
//!
//! - A lowercase tag becomes an `Element` with attribute children.
//! - An uppercase tag is a **component** (reflect-patched, inserted) or a
//!   **template** (built with input props). The macro cannot know which, so it
//!   emits a static struct update `Foo { a: a.into(), ..Default::default() }`
//!   dispatched at runtime through `IntoSnippetBundle` (a `Component` inserts, a
//!   build-subtree `Template` builds).
//! - A bare `{..}` in attribute position is a **spread**: components/templates
//!   inserted onto the entity, also through `IntoSnippetBundle`.
//! - An attribute or text `{..}` is a **value**: a Rust expression, lifted via
//!   `IntoSnippet`.
//! - `<slot/>` lowers to a `SlotTarget` marker; `slot="x"` on a
//!   node lowers to a `SlotChild` marker. The walker resolves them.
//! - `on*` events lower to observers, taking a rust handler expression. A
//!   `bx:event:<event>` is the BSX seam's JavaScript half and is not lowered here; in
//!   `rsx!` it stays an ordinary attribute.
use super::ast::*;
use alloc::format;
use alloc::vec;
use alloc::vec::Vec;
use proc_macro2::TokenStream;
use quote::quote;

/// Lower a list of root nodes to a single [`Bundle`] expression: one node
/// directly, none to an empty bundle, many to a fragment spawning each child.
pub(crate) fn lower_nodes(nodes: &[RsxNode]) -> TokenStream {
	match nodes.len() {
		1 => tokenize_node(&nodes[0]),
		0 => quote! { () },
		_ => {
			let items = nodes.iter().map(tokenize_node);
			quote! { children![#(#items),*] }
		}
	}
}

/// Tokenize a single node into a bundle expression.
fn tokenize_node(node: &RsxNode) -> TokenStream {
	match node {
		RsxNode::Element(el) => tokenize_element(el),
		RsxNode::Text(text) => {
			let value = text.value();
			quote! { Value::new(#value) }
		}
		RsxNode::Block(block) => {
			// text-position `{expr}`: a value lifted via `IntoSnippet`.
			quote! { (#block).into_snippet() }
		}
		RsxNode::Comment(value) => quote! { Comment::new(#value) },
		RsxNode::Doctype(value) => quote! { Doctype::new(#value) },
		RsxNode::Fragment(fragment) => {
			let items: Vec<TokenStream> =
				fragment.children.iter().map(tokenize_node).collect();
			match items.len() {
				1 => items.into_iter().next().unwrap(),
				_ => quote! { children![#(#items),*] },
			}
		}
	}
}

/// Tokenize an element, dispatching on tag kind: `<slot>` -> slot target,
/// uppercase -> component/template, lowercase -> HTML element. `<Slot>` is
/// refused with the spelling to use, as the BSX parser refuses it.
fn tokenize_element(el: &RsxElement) -> TokenStream {
	let tag = el.name.value();
	if tag == "slot" {
		tokenize_slot(el)
	} else if tag == "Slot" {
		syn::Error::new(
			el.name.span(),
			"`<Slot>` is spelled `<slot>`, HTML's own element",
		)
		.into_compile_error()
	} else if tag.starts_with(|ch: char| ch.is_uppercase()) {
		tokenize_component(el, &tag)
	} else {
		tokenize_html_element(el, &tag)
	}
}

/// Lower a `<slot/>` placeholder to a `SlotTarget` marker. `<slot name="x"/>`
/// targets the named slot; children are the fallback rendered when the caller
/// supplies no matching content (the walker drops them otherwise).
///
/// An Astro-style transfer `<slot name="x" slot="y"/>`
/// forwards content received in this template's `x` slot into the `y` slot of
/// the enclosing template: it lowers to both a `SlotTarget` and a `SlotChild`,
/// which the walker re-opens as it composes.
fn tokenize_slot(el: &RsxElement) -> TokenStream {
	let target = match slot_name_attr(el) {
		Some(name) => quote! { SlotTarget::named(#name) },
		None => quote! { SlotTarget::new() },
	};
	let mut parts: Vec<TokenStream> = vec![target];
	// a transfer also carries a `SlotChild` routing it into a parent slot.
	if let Some(transfer) = el.attributes.iter().find_map(|attr| {
		let RsxAttr::Keyed(attr) = attr else {
			return None;
		};
		let key = attr.key_str();
		(key == "slot").then(|| slot_child_marker(attr))
	}) {
		parts.push(transfer);
	}
	let fallback: Vec<TokenStream> =
		el.children.iter().map(tokenize_node).collect();
	if !fallback.is_empty() {
		parts.push(quote! { children![#(#fallback),*] });
	}
	match parts.len() {
		1 => parts.into_iter().next().unwrap(),
		_ => quote! { (#(#parts),*) },
	}
}

/// Read a `<slot name="x"/>`'s `name` attribute (string literals only).
fn slot_name_attr(el: &RsxElement) -> Option<alloc::string::String> {
	el.attributes.iter().find_map(|attr| {
		let RsxAttr::Keyed(attr) = attr else {
			return None;
		};
		(attr.key_str() == "name")
			.then(|| attr.value_literal_string())
			.flatten()
	})
}

/// Extract a node's `slot="name"` routing attribute, marking
/// content destined for a parent template's named slot. Default-slot content has
/// no such attribute.
fn node_slot_child(node: &RsxNode) -> Option<TokenStream> {
	let RsxNode::Element(el) = node else {
		return None;
	};
	el.attributes.iter().find_map(|attr| {
		let RsxAttr::Keyed(attr) = attr else {
			return None;
		};
		let key = attr.key_str();
		if key != "slot" {
			return None;
		}
		Some(slot_child_marker(attr))
	})
}

/// Tokenize a lowercase HTML element like `<div foo="bar">child</div>`.
fn tokenize_html_element(el: &RsxElement, tag: &str) -> TokenStream {
	let mut parts: Vec<TokenStream> = Vec::new();
	parts.push(quote! { Element::new(#tag) });

	let mut attr_entries: Vec<TokenStream> = Vec::new();
	let mut extra: Vec<TokenStream> = Vec::new();

	for attr in &el.attributes {
		match attr {
			RsxAttr::Spread(block) => {
				// bare `{..}` spread: components/templates onto this entity.
				extra.push(quote! { (#block).into_snippet_bundle() });
			}
			RsxAttr::Keyed(attr) => {
				let key = attr.key_str();
				// `slot` route this element into a parent's named slot;
				// emitted as a `SlotChild` marker, not an HTML attribute.
				if key == "slot" {
					extra.push(slot_child_marker(attr));
					continue;
				}
				let value = attr.value_expr();
				match (key.starts_with("on"), value) {
					(true, Some(val)) => {
						// `on*` event handler -> observer.
						extra.push(quote! { (#val).into_snippet() });
					}
					(true, None) => extra.push(
						syn::Error::new(
							attr.key.span(),
							"event attribute requires a handler value",
						)
						.into_compile_error(),
					),
					(false, Some(val)) => attr_entries.push(quote! {
						(Attribute::new(#key), Value::new(#val))
					}),
					(false, None) => attr_entries.push(quote! {
						Attribute::new(#key)
					}),
				}
			}
		}
	}

	if !attr_entries.is_empty() {
		parts.push(quote! { related!(Attributes[#(#attr_entries),*]) });
	}
	parts.extend(extra);

	let child_tokens: Vec<TokenStream> =
		el.children.iter().map(tokenize_node).collect();
	if !child_tokens.is_empty() {
		parts.push(quote! { children![#(#child_tokens),*] });
	}

	quote! { (#(#parts),*) }
}

/// Emit the `SlotChild` marker for a `slot` routing attribute.
fn slot_child_marker(attr: &RsxKeyedAttr) -> TokenStream {
	match attr.value_literal_string() {
		Some(name) => quote! { SlotChild::named(#name) },
		None => quote! { SlotChild::new() },
	}
}

/// Tokenize a capitalized tag `<Foo a=x b/>` to a component patch / template
/// build, dispatched at runtime by `IntoSnippetBundle`.
///
/// Values lower to assignments over a default, `let mut props = Foo::default();
/// props.a = x.into_prop(); props.b = true.into_prop();`, see `IntoProp`. An
/// assignment names only the fields written, so a type authorable from another
/// module needs those fields `pub` and no others; a functional update
/// (`..Default::default()`) would demand every field be nameable. Caller
/// content becomes children carrying `SlotChild` markers, matched to the
/// template's `SlotTarget`s by the walker. Bare `{..}` attrs spread extra
/// components/templates onto the same entity.
fn tokenize_component(el: &RsxElement, tag: &str) -> TokenStream {
	let tag_span = el.name.span();
	let Some(tag_path) = el.name.as_path() else {
		return syn::Error::new(
			tag_span,
			format!("invalid component path: `{tag}`"),
		)
		.into_compile_error();
	};

	let mut fields: Vec<TokenStream> = Vec::new();
	let mut spreads: Vec<TokenStream> = Vec::new();
	let mut self_slot: Option<TokenStream> = None;

	for attr in &el.attributes {
		match attr {
			RsxAttr::Keyed(attr) => {
				let key = attr.key_str();
				// a `slot` on the component tag routes the whole built
				// component into a parent's named slot.
				if key == "slot" {
					self_slot = Some(slot_child_marker(attr));
					continue;
				}
				let field = syn::Ident::new(&key, attr.key.span());
				match attr.value_expr() {
					// a string literal is a type the field's `FromLit` reads
					// as a constant, so a path prop checks it as it builds
					Some(syn::Expr::Lit(syn::ExprLit {
						lit: syn::Lit::Str(lit),
						..
					})) => fields.push(quote! {
						__props.#field = {
							struct __Lit;
							impl StaticStr for __Lit {
								const TEXT: &'static str = #lit;
							}
							FromLit::from_lit::<__Lit>()
						};
					}),
					Some(val) => fields
						.push(quote! { __props.#field = (#val).into_prop(); }),
					// a flag attribute is `true`
					None => fields
						.push(quote! { __props.#field = (true).into_prop(); }),
				}
			}
			RsxAttr::Spread(block) => {
				spreads.push(quote! { (#block).into_snippet_bundle() });
			}
		}
	}

	// the patch over default, dispatched insert-vs-build. The type position
	// applies the tag's default generics, so `<Repeat/>` is `Repeat<(), ()>`.
	let patch = quote! {
		{
			let mut __props =
				<#tag_path as ::core::default::Default>::default();
			#(#fields)*
			__props
		}.into_snippet_bundle()
	};

	let mut parts: Vec<TokenStream> = Vec::new();
	parts.push(patch);
	parts.extend(spreads);

	// caller content: each child spawns its own entity carrying a `SlotChild`
	// marker, routed by the walker. A child with its own `slot=`
	// already emits a named `SlotChild` via its element lowering; an unmarked
	// child goes to the default slot, so wrap it here.
	let child_tokens: Vec<TokenStream> = el
		.children
		.iter()
		.map(|child| {
			let inner = tokenize_node(child);
			if node_slot_child(child).is_some() {
				inner
			} else {
				quote! { (#inner, SlotChild::new()) }
			}
		})
		.collect();
	if !child_tokens.is_empty() {
		parts.push(quote! { children![#(#child_tokens),*] });
	}

	let built = quote! { (#(#parts),*) };
	// if the tag itself routes into a parent's slot, carry that marker too.
	match self_slot {
		Some(marker) => quote! { (#built, #marker) },
		None => built,
	}
}
