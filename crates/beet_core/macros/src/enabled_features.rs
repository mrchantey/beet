extern crate std;
use alloc::format;
use alloc::string::String;
use alloc::string::ToString;
use alloc::vec::Vec;
use proc_macro2::Span;
use proc_macro2::TokenStream;
use quote::quote;

/// Expands to the calling crate's enabled cargo features as a `&[&str]`,
/// every `[features]` key of its manifest but `default` behind a `cfg`.
pub fn impl_enabled_features(input: TokenStream) -> TokenStream {
	if !input.is_empty() {
		return syn::Error::new(
			Span::call_site(),
			"enabled_features!() takes no arguments",
		)
		.into_compile_error();
	}
	match manifest_features() {
		Ok((manifest_path, features)) => quote! {{
			// tracks the manifest, so a feature added to it re-expands
			const _: &[u8] = include_bytes!(#manifest_path);
			// typed, since a crate declaring no feature has none to infer from
			const FEATURES: &[&str] = &[#(#[cfg(feature = #features)] #features,)*];
			FEATURES
		}},
		Err(err) => {
			syn::Error::new(Span::call_site(), err).into_compile_error()
		}
	}
}

/// Expands to the calling crate's feature graph as a `&[(&str, &[&str])]`:
/// every `[features]` key of its manifest, `default` included, with the
/// features of the same crate it enables, so a build at any set of features
/// can be told apart from what those features imply without cargo.
pub fn impl_feature_graph(input: TokenStream) -> TokenStream {
	if !input.is_empty() {
		return syn::Error::new(
			Span::call_site(),
			"feature_graph!() takes no arguments",
		)
		.into_compile_error();
	}
	match manifest_graph() {
		Ok((manifest_path, graph)) => {
			let entries = graph.iter().map(|(feature, enables)| {
				quote! { (#feature, &[#(#enables),*]) }
			});
			quote! {{
				// tracks the manifest, so a feature added to it re-expands
				const _: &[u8] = include_bytes!(#manifest_path);
				const GRAPH: &[(&str, &[&str])] = &[#(#entries,)*];
				GRAPH
			}}
		}
		Err(err) => {
			syn::Error::new(Span::call_site(), err).into_compile_error()
		}
	}
}

/// The calling crate's manifest path and its feature names but `default`,
/// sorted.
fn manifest_features() -> Result<(String, Vec<String>), String> {
	let (manifest_path, graph) = manifest_graph()?;
	let features = graph
		.into_iter()
		.map(|(feature, _)| feature)
		.filter(|feature| feature != "default")
		.collect();
	Ok((manifest_path, features))
}

/// The calling crate's manifest path and each of its features, sorted, with
/// the features of the same crate it enables: an entry naming another crate's
/// feature (`beet/web`) or a dependency (`dep:image`) is that crate's.
fn manifest_graph() -> Result<(String, Vec<(String, Vec<String>)>), String> {
	let (manifest_path, manifest) = manifest()?;
	let mut graph = manifest
		.get("features")
		.and_then(toml::Value::as_table)
		.map(|table| {
			table
				.iter()
				.map(|(feature, enables)| {
					let enables = enables
						.as_array()
						.into_iter()
						.flatten()
						.filter_map(toml::Value::as_str)
						.filter(|entry| {
							!entry.contains('/') && !entry.starts_with("dep:")
						})
						.map(ToString::to_string)
						.collect::<Vec<_>>();
					(feature.to_string(), enables)
				})
				.collect::<Vec<_>>()
		})
		.unwrap_or_default();
	graph.sort();
	Ok((manifest_path, graph))
}

/// Expands to the calling crate's declared lexicon authority as an
/// `Option<&'static str>`, its manifest's `[package.metadata.beet] lexicon`.
pub fn impl_crate_lexicon(input: TokenStream) -> TokenStream {
	if !input.is_empty() {
		return syn::Error::new(
			Span::call_site(),
			"crate_lexicon!() takes no arguments",
		)
		.into_compile_error();
	}
	match manifest_lexicon() {
		Ok((manifest_path, lexicon)) => {
			let lexicon = match lexicon {
				Some(lexicon) => {
					quote! { ::core::option::Option::Some(#lexicon) }
				}
				None => quote! { ::core::option::Option::None },
			};
			quote! {{
				// tracks the manifest, so a declared lexicon re-expands
				const _: &[u8] = include_bytes!(#manifest_path);
				#lexicon
			}}
		}
		Err(err) => {
			syn::Error::new(Span::call_site(), err).into_compile_error()
		}
	}
}

/// The calling crate's manifest path and the lexicon authority it declares
/// under `[package.metadata.beet] lexicon`, the one its types are named
/// under in place of `org.beet.vnd.<crate>`.
pub(crate) fn manifest_lexicon() -> Result<(String, Option<String>), String> {
	let (manifest_path, manifest) = manifest()?;
	let lexicon = manifest
		.get("package")
		.and_then(|package| package.get("metadata"))
		.and_then(|metadata| metadata.get("beet"))
		.and_then(|beet| beet.get("lexicon"))
		.and_then(toml::Value::as_str)
		.map(ToString::to_string);
	Ok((manifest_path, lexicon))
}

/// The calling crate's manifest path and its parsed manifest.
fn manifest() -> Result<(String, toml::Table), String> {
	let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")
		.map_err(|err| format!("CARGO_MANIFEST_DIR: {err}"))?;
	let manifest_path = format!("{manifest_dir}/Cargo.toml");
	let manifest: toml::Table = std::fs::read_to_string(&manifest_path)
		.map_err(|err| format!("{manifest_path}: {err}"))?
		.parse()
		.map_err(|err| format!("{manifest_path}: {err}"))?;
	Ok((manifest_path, manifest))
}
