extern crate std;
use alloc::string::String;
use alloc::string::ToString;
use beet_core_shared::prelude::*;
use proc_macro2::TokenStream;
use quote::quote;
use syn::DeriveInput;
use syn::LitStr;
use syn::parse_macro_input;

pub(crate) fn impl_lexicon_def(
	input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	let input = parse_macro_input!(input as DeriveInput);
	parse(input)
		.unwrap_or_else(|err| err.into_compile_error())
		.into()
}

fn parse(input: DeriveInput) -> syn::Result<TokenStream> {
	let def = def(&input)?;
	let beet_core = pkg_ext::internal_or_beet("beet_core");
	let ident = &input.ident;
	let (impl_generics, type_generics, where_clause) =
		input.generics.split_for_impl();
	Ok(quote! {
		impl #impl_generics #beet_core::prelude::LexiconDef for #ident #type_generics #where_clause {
			const DEF: #beet_core::prelude::DefId =
				#beet_core::prelude::def_id!(#def);
		}
	})
}

/// `#[lexicon_def(def = "..")]` verbatim, else the def id
/// `def_name_ext::def_id` computes from the lexicon (`#[lexicon_def(lexicon
/// = "..")]`, the manifest's `[package.metadata.beet] lexicon`, or the
/// crate's own) and the type name.
fn def(input: &DeriveInput) -> syn::Result<String> {
	let mut def = None;
	let mut lexicon = None;
	for attr in input
		.attrs
		.iter()
		.filter(|attr| attr.path().is_ident("lexicon_def"))
	{
		attr.parse_nested_meta(|meta| {
			let value = meta.value()?.parse::<LitStr>()?.value();
			if meta.path.is_ident("def") {
				def = Some(value);
			} else if meta.path.is_ident("lexicon") {
				lexicon = Some(value);
			} else {
				return Err(meta.error("expected `def` or `lexicon`"));
			}
			Ok(())
		})?;
	}
	if let Some(def) = def {
		return Ok(def);
	}
	if input.generics.type_params().next().is_some() {
		return Err(syn::Error::new_spanned(
			&input.ident,
			"a generic type's def id names its arguments, which a constant \
			 cannot know: name it with `#[lexicon_def(def = \"..\")]`",
		));
	}
	let crate_name = std::env::var("CARGO_CRATE_NAME").map_err(|err| {
		syn::Error::new_spanned(&input.ident, alloc::format!("{err}"))
	})?;
	let manifest = crate::enabled_features::manifest_lexicon()
		.map_err(|err| syn::Error::new_spanned(&input.ident, err))?
		.1;
	let authority = lexicon.or(manifest);
	Ok(def_name_ext::def_id(
		&crate_name,
		authority.as_deref(),
		&input.ident.to_string(),
	))
}
