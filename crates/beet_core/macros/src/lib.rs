#![no_std]
#![doc = include_str!("../README.md")]
extern crate alloc;
mod action;
mod as_any;
mod bundle_effect;
mod enabled_features;
mod entity_target_event;
mod getset;
mod lexicon_def;
mod main_attr;
#[cfg(feature = "rsx")]
mod rsx;
mod sendit;
mod string_primitive;
mod template;
mod test_attr;
mod to_tokens;

/// Implements `TokenizeSelf` for a struct or enum.
/// All fields must also implement `TokenizeSelf`.
///
/// If the type is a struct with private fields, please use the `to_tokens` attribute to specify
/// a constructor accepting all fields in the order they are defined.
///
/// `TokenizeSelf` is implemented for primitives and some other common types,
/// please open a pr if you want to add support for a type in an external crate.
///
/// ## Example
///
/// ```rust ignore
/// #[derive(ToTokens)]
/// #[to_tokens(Foo::new)]
/// struct Foo{
///   bar: String,
/// }
///
/// impl Foo{
///   pub fn new(bar: String) -> Self {
///     Self { bar }
///   }
/// }
/// ```
#[proc_macro_derive(ToTokens, attributes(to_tokens, field))]
pub fn derive_to_tokens(
	input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	to_tokens::impl_derive_to_tokens(input).into()
}

/// Creates a [SendWrapper](send_wrapper::SendWrapper) newtype that implements `Send` for a struct or enum.
///
/// ## Example
///
/// ```rust ignore
/// #[derive(Sendit)]
/// #[sendit(derive(Clone))]
/// struct Foo{
/// 	// some non-send field
///   bar: RefCell<String>,
/// }
///
/// /*
/// The above will generate the following code:
/// #[derive(Clone)]
/// struct FooSendit(pub send_wrapper::SendWrapper<Foo>);
/// */
/// ```
#[proc_macro_derive(Sendit, attributes(sendit))]
pub fn derive_sendit(
	input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	sendit::impl_sendit(input).into()
}

/// Implement [`Bundle`] for a struct that implements [`BundleEffect`].
///
/// ## Example
///
/// ```rust ignore
/// #[derive(BundleEffect)]
/// struct Foo{
///   bar: String,
/// }
/// impl BundleEffect for Foo {
///		fn apply(self, entity: &mut EntityWorldMut) { entity.insert(Bar); }
///	}
/// ```
#[proc_macro_derive(BundleEffect)]
pub fn bundle_effect(
	input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	bundle_effect::impl_bundle_effect(input).into()
}

/// Implements `AsAny` for a struct or enum, allowing it to be downcast at runtime.
#[proc_macro_derive(Any, attributes(event))]
pub fn as_any(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
	as_any::impl_as_any(input).into()
}

/// Macro for [`ActionEvent`]
///
/// ```ignore
/// #[derive(ActionEvent)]
/// /// Enable propagation using the given Traversal implementation
/// #[event(propagate = &'static ChildOf)]
/// /// Always propagate
/// #[event(auto_propagate)]
/// struct ExampleEvent;
/// ```
#[proc_macro_derive(ActionEvent, attributes(event))]
pub fn action_event(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
	entity_target_event::impl_action_event(input).into()
}
/// Macro for [`EntityTargetEvent`]
///
/// ```ignore
/// #[derive(EntityTargetEvent)]
/// /// Enable propagation using the given Traversal implementation
/// #[event(propagate = &'static ChildOf)]
/// /// Always propagate
/// #[event(auto_propagate)]
/// struct ExampleEvent;
/// ```
#[proc_macro_derive(EntityTargetEvent, attributes(event))]
pub fn entity_target_event(
	input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	entity_target_event::impl_entity_target_event(input).into()
}

/// A unified macro for handling all test cases:
/// - sync native
/// - sync wasm
/// - async native
/// - async wasm
///
/// In the case of sync tests this simply replaces `#[beet::test]` with `#[test]`.
///
/// ## Parameters
///
/// - `timeout_ms`: Optional per-test timeout in milliseconds. Overrides suite-level timeout.
///
/// ```ignore
/// # use beet::prelude::*;
///
/// #[beet::test]
/// fn example_test() {
/// 	assert_eq!(2 + 2, 4);
/// }
///
/// #[beet::test]
/// async fn example_async_test() {
/// 	// some cross-platform async function 🥳
/// }
///
/// #[beet::test(timeout_ms = 100)]
/// async fn example_quick_test() {
/// 	// this test will timeout after 100ms
/// }
///
///
/// ```
#[proc_macro_attribute]
pub fn beet_test(
	attr: proc_macro::TokenStream,
	input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	test_attr::impl_test_attr(attr, input)
		.unwrap_or_else(syn::Error::into_compile_error)
		.into()
}

/// The calling crate's enabled cargo features, as a `&[&str]` of every
/// `[features]` key in its manifest but `default`.
///
/// ```rust ignore
/// # use beet_core::prelude::*;
/// let features: &[&str] = enabled_features!();
/// features.contains(&"std").xpect_true();
/// ```
#[proc_macro]
pub fn enabled_features(
	input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	enabled_features::impl_enabled_features(input.into()).into()
}

/// The calling crate's feature graph, as a `&[(&str, &[&str])]` of every
/// `[features]` key in its manifest, `default` included, and the features
/// of the same crate each enables.
///
/// ```rust ignore
/// # use beet_core::prelude::*;
/// let graph: &[(&str, &[&str])] = feature_graph!();
/// ```
#[proc_macro]
pub fn feature_graph(
	input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	enabled_features::impl_feature_graph(input.into()).into()
}

/// Expands to the calling crate's declared lexicon authority, its
/// manifest's `[package.metadata.beet] lexicon`, as an
/// `Option<&'static str>`: the authority its types are named under in place
/// of `org.beet.vnd.<crate>`.
///
/// ```ignore
/// let lexicon: Option<&str> = crate_lexicon!();
/// ```
#[proc_macro]
pub fn crate_lexicon(
	input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	enabled_features::impl_crate_lexicon(input.into()).into()
}

/// JSX-like macro lowering HTML-like markup to an `impl Template<Output = ()>`
/// built through beet's template substrate (`spawn_template`).
///
/// Lowercase tags become elements, uppercase tags resolve to a component
/// (reflect-patched) or a `#[template]` (built with input props), bare `{..}`
/// attributes spread components/templates onto the entity, attribute/text
/// `{..}` are Rust expressions, `<slot>`/`slot` lower to slot markers, and
/// `on*` handlers lower to observers.
///
/// The lowered [`Snippet`] is both a [`Template`] and a [`Bundle`], so a helper
/// can return the simpler `impl Bundle`.
///
/// Tags and the lowered types resolve in the calling file's scope, so it needs
/// `use beet_core::prelude::*` in scope like any other code. The expansion
/// deliberately imports nothing: an injected glob would shadow the call site,
/// silently binding a tag to a same-named type the caller never meant (bevy_ui's
/// `Button` over the authored widget, say).
///
/// ## Example
///
/// ```rust ignore
/// fn example_ui() -> impl Bundle {
///     rsx! {
///         <div class="container">
///             <span>"hello"</span>
///         </div>
///     }
/// }
/// ```
#[cfg(feature = "rsx")]
#[proc_macro]
pub fn rsx(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
	rsx::impl_rsx(input)
}

/// Authors a function component that registers a template on the substrate.
///
/// From `fn Name(p1: T1, p2: T2, ..) -> impl Bundle` (body written as
/// `rsx! { .. }`) it derives the prop schema from the signature and emits a
/// registered template type `Name` building the body's subtree. There is no
/// `NameProps` struct and no compile-time call-site prop checking; props are
/// runtime-verified input values. `#[template(system)]` reads world/ancestor
/// state at build time (non-`#[prop]` params are Bevy `SystemParam`s, plus an
/// optional bare `Entity` param bound to the entity being built, so a body can
/// resolve its own ancestry).
///
/// Prop grammar: a bare field or `#[prop(default)]` is optional (type default);
/// `#[prop(default = expr)]` defaults to `expr`; `#[prop(required)]` is required
/// (a missing required prop is a graceful error). A prop takes its own type or
/// an `Option` of it; a string prop accepts a `&str`.
///
/// A template may return `Result<impl Bundle>` when its body can genuinely fail
/// (parsing a declared uri, rendering a deploy config): the `?` lands on the
/// build's own result, so the failure rides `TemplateError` like any other build
/// error instead of unwrapping. This holds for `#[template(system)]` too, where
/// the error is raised out of the build closure.
///
/// ```rust ignore
/// #[template]
/// fn Button(label: String, variant: ButtonVariant) -> impl Bundle {
///     rsx! { <button>{label} <slot/></button> }
/// }
/// ```
#[proc_macro_attribute]
pub fn template(
	attr: proc_macro::TokenStream,
	item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	template::impl_template(attr, item)
}

/// Entry point macro for async `main` functions, using [`async_executor::LocalExecutor`].
///
/// Works like a standard async main entry point but uses `async-executor` for a lightweight, dependency-light runtime.
///
/// # Requirements
///
/// - Must be applied to an `async fn main()`
/// - Not supported on `wasm32` targets
///
/// # Example
///
/// ```ignore
/// #[beet::main]
/// async fn main() {
///   // async code here
/// }
///
/// #[beet::main]
/// async fn main() -> Result {
///   // async code returning a Result
///   Ok(())
/// }
/// ```
#[proc_macro_attribute]
pub fn beet_main(
	attr: proc_macro::TokenStream,
	input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	main_attr::impl_main_attr(attr, input)
		.unwrap_or_else(syn::Error::into_compile_error)
		.into()
}

/// Turns a function into an action component: a struct named after the
/// function, requiring the `Action` its handler implements.
///
/// - `#[field]` parameters become struct fields, read live off the caller
///   entity at call time, or for middleware off the nearest entity at or
///   above it.
/// - `#[param(path)]` parameters are segments of the route's path, following
///   the path the scene names (`<Route path="get" {Get}/>`) in argument order:
///   the type alone decides the segment, a `Vec` taking one or more, an `Option`
///   none too, and `#[param(path, rest)]` the remaining segments as one value.
/// - `#[param]` parameters (a doc comment and an optional `short = 'x'`) and
///   `Params<T>` parameters are request params, parsed off the request before
///   the body runs and declared by the same signature, so `--help` lists them
///   and a strict url space accepts them. `AnyParams` takes every param. An
///   action taking params returns `Result`, a bad param being the caller's
///   `400`, and its input is a request, `RequestParts` when it names none.
///
/// `#[action(exchange)]` adapts an action that is not `Request -> Response` to
/// the requests a route answers.
///
/// The full grammar is in `beet_action`'s README.
///
/// ```rust ignore
/// #[action(exchange)]
/// #[derive(Default, Clone, Component, Reflect)]
/// async fn Serve(
///     /// The package to serve.
///     #[param(path, rest)] package: String,
///     /// The port to listen on.
///     #[param] port: u16,
/// ) -> Result<String> {
///     Ok(format!("{package} on {port}"))
/// }
/// ```
#[proc_macro_attribute]
pub fn action(
	attr: proc_macro::TokenStream,
	item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	action::impl_action(attr, item)
}

/// Generate getter methods for struct fields.
///
/// All methods are `pub` by default and return `&T`.
///
/// ## Struct-level attributes
///
/// - `#[get(clone)]` - return `T` via `.clone()` by default
/// - `#[get(copy)]` - return `T` by copy by default
/// - `#[get(vis = private)]` - set default visibility
/// - `#[get(unwrap_trait)]` - unwrap `Box<dyn Trait>` / `Arc<dyn Trait>`
/// - `#[get(skip)]` - skip every field without its own `#[get]`, a bare one
///   opting a field in
///
/// ## Field-level attributes
///
/// - `#[get(skip)]` - skip this field
/// - `#[get(clone)]`, `#[get(copy)]`, `#[get(vis = pub_crate)]` - override per field
/// - `#[get(unwrap_trait)]` - unwrap trait wrapper for this field
///
/// ```ignore
/// #[derive(Get)]
/// #[get(copy)]
/// pub struct Point {
///     x: f32,
///     #[get(clone, vis = private)]
///     name: String,
/// }
/// ```
#[proc_macro_derive(Get, attributes(get))]
pub fn derive_get(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
	getset::get::impl_get(input)
}

/// Generate mutable getter methods for struct fields.
///
/// All methods are `pub` by default and return `&mut T`.
/// Method names follow the `field_mut` convention.
///
/// ```ignore
/// #[derive(GetMut)]
/// pub struct Foo {
///     #[get_mut(vis = pub_crate)]
///     name: String,
///     #[get_mut(skip)]
///     secret: String,
/// }
/// ```
#[proc_macro_derive(GetMut, attributes(get_mut))]
pub fn derive_get_mut(
	input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	getset::get_mut::impl_get_mut(input)
}

/// Generate setter methods for struct fields.
///
/// All methods are `pub` by default, take `&mut self`, and return `&mut Self`.
/// Method names follow the `set_field` convention.
///
/// ## Options
///
/// - `unwrap_option` - accept `T` instead of `Option<T>`, wrapping with `Some`
/// - `unwrap_trait` - accept `impl Trait` for `Box<dyn Trait>` / `Arc<dyn Trait>`
///
/// ```ignore
/// #[derive(Set)]
/// pub struct Config {
///     name: String,
///     #[set(unwrap_option)]
///     label: Option<String>,
///     #[set(unwrap_trait)]
///     handler: Box<dyn Handler>,
/// }
/// ```
#[proc_macro_derive(Set, attributes(set))]
pub fn derive_set(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
	getset::set::impl_set(input)
}

/// Generate builder-style setter methods for struct fields.
///
/// All methods are `pub` by default, take `mut self`, and return `Self`.
/// Method names follow the `with_field` convention.
///
/// ## Options
///
/// - `unwrap_option` - accept `T` instead of `Option<T>`, wrapping with `Some`
/// - `unwrap_trait` - accept `impl Trait` for `Box<dyn Trait>` / `Arc<dyn Trait>`
/// - `skip` - on a field, generate nothing for it; on the struct, generate
///   only for the fields carrying their own `#[set_with]`, ie a renderer
///   exposing its configuration among its walk state
///
/// ```ignore
/// #[derive(SetWith)]
/// pub struct Config {
///     name: String,
///     #[set_with(unwrap_option)]
///     label: Option<String>,
/// }
///
/// let config = Config::default().with_name("hello".into()).with_label("world".into());
/// ```
#[proc_macro_derive(SetWith, attributes(set_with))]
pub fn derive_set_with(
	input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	getset::set_with::impl_set_with(input)
}

/// Derive `LexiconDef`, a type's name in a record: its def id, computed from
/// its type path by the rule `beet_core_shared`'s `def_name_ext` holds, the
/// one the runtime's `DefIds` computes every other stored type's by.
///
/// - **The lexicon** is the crate's: a `beet_*` crate is `org.beet.` and the
///   rest of its name lowercase with its underscores dropped (`beet_ui` as
///   `org.beet.ui`, `beet_foo_bar` as `org.beet.foobar`), a crate declaring
///   `[package.metadata.beet] lexicon` in its manifest that authority, and any
///   other crate `org.beet.vnd.` and its name the same way
///   (`org.beet.vnd.bevyecs`).
/// - **The name** is the type's ident lower camel cased, the module path
///   dropped so a move renames nothing stored, each generic argument's ident
///   appended upper camel cased (`Align<GroupSteerer>` as
///   `alignGroupSteerer`).
/// - **The override**, `#[lexicon_def(def = "..")]`, names it verbatim, and
///   is required where the computed name passes 63 characters. A lexicon's
///   main def is written bare.
///
/// ```ignore
/// #[derive(LexiconDef)]
/// pub struct Provenance;   // in beet_core: org.beet.core#provenance
///
/// #[derive(LexiconDef)]
/// #[lexicon_def(lexicon = "com.example.plugin")]
/// pub struct Thing;   // com.example.plugin#thing
///
/// #[derive(LexiconDef)]
/// #[lexicon_def(def = "org.beet.scene#body")]
/// pub struct SceneBody;
/// ```
#[proc_macro_derive(LexiconDef, attributes(lexicon_def))]
pub fn derive_lexicon_def(
	input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	lexicon_def::impl_lexicon_def(input)
}

/// The conversions a validated string newtype shares, for a tuple struct over
/// one `SmolStr` whose type supplies `parse(&str) -> Result<Self>`, the only
/// way in, so every value holds the invariants `parse` checks.
///
/// Generates `as_str`, `Display` and `AsRef<str>` over the text, `FromStr` and
/// `TryFrom<SmolStr>` through `parse`, and `From<Self> for SmolStr`. Serde
/// rides the last two, so a deserialized value is validated like a parsed one:
/// pair the derive with `#[serde(try_from = "SmolStr", into = "SmolStr")]`.
/// Never derive a `Default` that `parse` refuses, ie the empty text.
///
/// ```ignore
/// #[derive(StringPrimitive, Serialize, Deserialize)]
/// #[serde(try_from = "SmolStr", into = "SmolStr")]
/// pub struct Nsid(SmolStr);
///
/// impl Nsid {
///     pub fn parse(text: &str) -> Result<Self> { .. }
/// }
/// ```
#[proc_macro_derive(StringPrimitive)]
pub fn derive_string_primitive(
	input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
	string_primitive::impl_string_primitive(input)
}
