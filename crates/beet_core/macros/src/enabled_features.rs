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
			&[#(#[cfg(feature = #features)] #features,)*]
		}},
		Err(err) => {
			syn::Error::new(Span::call_site(), err).into_compile_error()
		}
	}
}

/// The calling crate's manifest path and its feature names, sorted.
fn manifest_features() -> Result<(String, Vec<String>), String> {
	let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")
		.map_err(|err| format!("CARGO_MANIFEST_DIR: {err}"))?;
	let manifest_path = format!("{manifest_dir}/Cargo.toml");
	let manifest: toml::Table = std::fs::read_to_string(&manifest_path)
		.map_err(|err| format!("{manifest_path}: {err}"))?
		.parse()
		.map_err(|err| format!("{manifest_path}: {err}"))?;
	let mut features = manifest
		.get("features")
		.and_then(toml::Value::as_table)
		.map(|table| {
			table
				.keys()
				.filter(|key| key.as_str() != "default")
				.map(ToString::to_string)
				.collect::<Vec<_>>()
		})
		.unwrap_or_default();
	features.sort();
	Ok((manifest_path, features))
}
