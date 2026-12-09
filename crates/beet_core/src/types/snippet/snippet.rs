//! The lowering-target runtime the `rsx!` macro emits into.
//!
//! `rsx!` lowers markup to a tree of [`Bundle`]s built on the
//! [`Element`](crate::prelude::Element)/[`Attribute`](crate::prelude::Attribute)/`children!`/[`Value`](crate::prelude::Value)
//! base, wrapped at the root by [`snippet`] into an
//! [`impl Template<Output = ()>`](Template) the substrate's `spawn_template`
//! accepts. This mirrors the marker-based blanket-impl pattern of
//! [`IntoBundle`](crate::prelude::IntoBundle), targeting the template substrate.
//!
//! Two traits carry the lowering:
//!
//! - [`IntoSnippet`] lifts a markup tree value (text, `{expr}`, `Vec`,
//!   `Option`, tuple) into a [`Bundle`]. This is what attribute values, text
//!   nodes, and child positions flow through.
//! - [`IntoSnippetBundle`] dispatches an uppercase tag or a bare-`{..}` spread:
//!   a [`Bundle`] (a reflect-patch component, a tuple, a helper) inserts onto
//!   the entity, a [`BuildTemplate`] builds its subtree into the entity. The
//!   macro cannot know which a path resolves to, so it lowers both through this
//!   trait.
use crate::prelude::*;
use alloc::sync::Arc;
use bevy::ecs::spawn::SpawnIter;
use bevy::ecs::system::IntoObserverSystem;
use bevy::ecs::template::Template;
use bevy::ecs::template::TemplateContext;
use bevy::platform::sync::Mutex;
use variadics_please::all_tuples;

/// A lowered `rsx!` tree (a *snippet*: a tree of XML nodes, the authored unit),
/// usable three ways:
///
/// - as an [`impl Template<Output = ()>`](Template) inserting its bundle into
///   the build target (`world.spawn_template(rsx!{..})`);
/// - as a [`Bundle`] (via [`BundleEffect`](crate::prelude::BundleEffect))
///   inserting its bundle directly (`world.spawn(rsx!{..})`,
///   `children![rsx!{..}]`, `(rsx!{..}, other)`);
/// - as an [`IntoSnippet`] value that, in a child position, builds into a fresh
///   child entity.
///
/// Holds the bundle as a take-once effect in a shared cell so it satisfies
/// [`Template::clone_template`] and `Clone` without the bundle being `Clone`.
#[derive(Clone, BundleEffect)]
pub struct Snippet(Arc<Mutex<Option<OnSpawn>>>);

impl Snippet {
	/// Wraps an `rsx!` markup bundle into a [`Snippet`]: the
	/// [`impl Template<Output = ()>`](Template) the substrate can spawn, and an
	/// [`IntoSnippet`] value usable in a child position.
	///
	/// `world.spawn_template(rsx!{ .. })` builds the whole tree into the spawned
	/// root; a `<div>{rsx!{..}}</div>` (or a helper returning `rsx!{..}`) builds
	/// the snippet into a fresh child entity. This is the single root adapter
	/// every `rsx!` invocation emits.
	///
	/// The bundle is owned, not cloned: `spawn_template` builds a template exactly
	/// once, so the inner effect is take-once. [`Template::clone_template`] is
	/// still satisfiable (it hands back the same shared slot), but a built snippet
	/// cannot be rebuilt, which matches the eager-build contract.
	pub fn from_bundle(bundle: impl Bundle) -> Self {
		Snippet(Arc::new(Mutex::new(Some(OnSpawn::insert(bundle)))))
	}

	/// Type-erase this snippet, for match arms whose branches build
	/// differently-shaped trees that `impl Trait` cannot unify.
	pub fn any_snippet(self) -> Snippet { self }

	/// Take and insert the held effect into `entity`, if not already built.
	fn build_into(&self, entity: &mut EntityWorldMut) {
		if let Some(effect) = self.0.lock().unwrap().take() {
			entity.insert(effect);
		}
	}

	/// The [`BundleEffect`](crate::prelude::BundleEffect) apply: insert the held
	/// bundle into the entity.
	fn effect(self, entity: &mut EntityWorldMut) { self.build_into(entity); }
}

subtree_template!(Snippet);

impl Template for Snippet {
	type Output = ();
	fn build_template(&self, cx: &mut TemplateContext) -> Result<()> {
		self.build_into(cx.entity);
		OK
	}
	fn clone_template(&self) -> Self { self.clone() }
}

// `Snippet` is a `Bundle` (via `BundleEffect`), so it flows through the
// `IntoSnippet` bundle blanket: in a child position `children!` already spawns
// it as a fresh child entity, and its bundle is inserted there.

/// Convert a provided value into a prop field, the conversion the `rsx!`
/// component lowering uses for `<Foo field=value/>`.
///
/// Deliberately not `From`: the field is the value's own type, or an
/// `Option` of it. Each impl unifies the value with the target directly, so a
/// bare literal takes the field's type (`x=1.5` on an `f32` or `Option<f32>`
/// prop, `n=3` on a `u32`) with no fallback, and an `Option<T>` prop accepts
/// both a `T` and an `Option<T>`. A `From` blanket would forbid the `Option`
/// wrap (core already has `From<T> for Option<T>`) and could never pin a float
/// literal, since `f32: From<f64>` does not exist.
///
/// A string expression reaches any [`StrProp`] field, so `label={name}` fills
/// a [`SmolStr`], [`String`] or [`Url`] prop, or an `Option` of one; a string
/// *literal* lowers through [`FromLit`] instead, which also fills a path prop
/// and checks it as the code builds. Anything else is spelled as in plain
/// Rust.
pub trait IntoProp<F> {
	/// Convert into the field type `F`.
	fn into_prop(self) -> F;
}

impl<T> IntoProp<T> for T {
	fn into_prop(self) -> T { self }
}

/// A value flows into an `Option<T>` prop as `Some`, so an optional or required
/// prop accepts the bare inner value.
impl<T> IntoProp<Option<T>> for T {
	fn into_prop(self) -> Option<T> { Some(self) }
}

impl<T: StrProp> IntoProp<T> for &str {
	fn into_prop(self) -> T { T::from(self) }
}

impl<T: StrProp> IntoProp<Option<T>> for &str {
	fn into_prop(self) -> Option<T> { Some(T::from(self)) }
}

/// A prop type a string literal fills, ie `<Card title="Hi"/>` on a
/// [`SmolStr`] prop. Implement it for an owned string-like type of your own;
/// [`IntoProp`] then accepts a `&str` for that prop and an `Option` of it.
pub trait StrProp: for<'a> From<&'a str> {}

impl StrProp for SmolStr {}
impl StrProp for String {}
impl StrProp for Url {}

/// A string literal as a type, ie `"blog"` in `<Pub path="blog"/>`: the
/// `rsx!` lowering declares one per literal prop, so the field's [`FromLit`]
/// sees the text as a constant and may check it as the code builds.
pub trait StaticStr {
	/// The literal's text.
	const TEXT: &'static str;
}

/// A prop type an `rsx!` string literal fills, built from the literal
/// `L`: every [`StrProp`] takes any text, while a path type refuses text that
/// is not one, failing the build rather than the render.
///
/// ```
/// # use beet_core::prelude::*;
/// struct Blog;
/// impl StaticStr for Blog {
/// 	const TEXT: &'static str = "blog";
/// }
/// FwdPath::from_lit::<Blog>().xpect_eq(fwd_path!("blog"));
/// ```
///
/// ```compile_fail
/// # use beet_core::prelude::*;
/// struct Escape;
/// impl StaticStr for Escape {
/// 	const TEXT: &'static str = "../escape";
/// }
/// let _ = FwdPath::from_lit::<Escape>();
/// ```
pub trait FromLit: Sized {
	/// This type from the literal `L`.
	fn from_lit<L: StaticStr>() -> Self;
}

impl<T: StrProp> FromLit for T {
	fn from_lit<L: StaticStr>() -> Self { T::from(L::TEXT) }
}

impl<T: FromLit> FromLit for Option<T> {
	fn from_lit<L: StaticStr>() -> Self { Some(T::from_lit::<L>()) }
}

impl FromLit for &'static str {
	fn from_lit<L: StaticStr>() -> Self { L::TEXT }
}

impl FromLit for FwdPath {
	fn from_lit<L: StaticStr>() -> Self {
		const {
			assert!(
				FwdPath::is_canonical(L::TEXT),
				"a `FwdPath` prop literal is canonical: no leading or trailing `/`, and no empty, `.` or `..` segment"
			)
		};
		FwdPath::from_canonical(L::TEXT)
	}
}

impl FromLit for WsPath {
	fn from_lit<L: StaticStr>() -> Self {
		WsPath::from_fwd_path(FwdPath::from_lit::<L>())
	}
}

impl FromLit for PathSegment {
	fn from_lit<L: StaticStr>() -> Self {
		const {
			assert!(
				PathSegment::is_canonical(L::TEXT),
				"a `PathSegment` prop literal is one plain segment: never empty, no `/` or `\\`, and neither `.` nor `..`"
			)
		};
		PathSegment::from_canonical(L::TEXT)
	}
}

/// Lift `self` into a [`Bundle`] for an `rsx!` markup position (text, `{expr}`,
/// attribute value, child list). The marker `M` disambiguates the blanket impls,
/// mirroring [`IntoBundle`](crate::prelude::IntoBundle).
///
/// This is deliberately close to [`IntoBundle`]: the `rsx!` lowering routes
/// text and block child positions through [`IntoSnippet::into_snippet`] so
/// authors can write `<p>"Title: " {title}</p>` rather than spelling out
/// `Value::new(_)`.
pub trait IntoSnippet<M> {
	/// Lift into a bundle.
	fn into_snippet(self) -> impl Bundle;
}

/// Pass-through marker for values already a [`Bundle`].
pub struct SnippetBundleMarker;
/// All non-bundle impls carry this so they stay distinct from the bundle
/// pass-through in variadic tuples.
pub struct NotSnippetBundleMarker;
/// Marker for primitives lifted through `Into<Value>`.
pub struct SnippetValueMarker;
/// Marker distinguishing variadic tuple impls from the blanket impls.
pub struct SnippetTupleMarker;
/// Marker for the observer (`on*` handler) lift.
pub struct SnippetObserverMarker;

impl<T: Bundle> IntoSnippet<SnippetBundleMarker> for T {
	fn into_snippet(self) -> impl Bundle { self }
}

/// Primitives (`&str`, `String`, numerics, `bool`, …) become a
/// [`Value`](crate::prelude::Value).
impl<T: Into<Value>> IntoSnippet<(NotSnippetBundleMarker, SnippetValueMarker)>
	for T
{
	fn into_snippet(self) -> impl Bundle {
		let value: Value = self.into();
		value
	}
}

/// An `on*` event handler closure becomes an observer on the spawning entity.
impl<T, E, M>
	IntoSnippet<(NotSnippetBundleMarker, (SnippetObserverMarker, E, M))> for T
where
	E: EventPattern,
	T: 'static + Send + Sync + IntoObserverSystem<E, M>,
{
	fn into_snippet(self) -> impl Bundle { OnSpawn::observe(self) }
}

/// `Option<T>` — present items lift, absent ones are a no-op.
impl<T, M> IntoSnippet<(NotSnippetBundleMarker, (Option<T>, M))> for Option<T>
where
	T: IntoSnippet<M>,
{
	fn into_snippet(self) -> impl Bundle {
		match self {
			Some(item) => OnSpawn::insert(item.into_snippet()),
			None => OnSpawn::new(|_| {}),
		}
	}
}

/// Marker for the existing-[`Entity`] reparent lift.
pub struct SnippetEntityMarker;

/// An existing [`Entity`] in a child position becomes a child of the snippet, by
/// reference (it is reparented, not respawned). Mirrors
/// [`IntoBundle`](crate::prelude::IntoBundle) for [`Entity`].
impl IntoSnippet<(NotSnippetBundleMarker, SnippetEntityMarker)> for Entity {
	fn into_snippet(self) -> impl Bundle {
		OnSpawn::new(move |entity| {
			let id = entity.id();
			entity.world_scope(|world| {
				world.entity_mut(self).insert(ChildOf(id));
			});
		})
	}
}

/// `Vec<T>` — each item becomes its own child entity. Spawning each item as a
/// distinct child is required: tupling several single-component effects onto one
/// entity is last-write-wins and would silently drop all but the last.
///
/// In a child position this lowers onto a tag-less wrapper (an entity with
/// [`Children`] but no [`Element`]) holding the items. Both renderers treat such
/// a node as transparent: the HTML walk emits no tag and recurses, and charcell
/// hoists the items into the parent's flow (so a collected `{items.map(..)}` grid
/// or list lays out as direct siblings rather than a nested box).
impl<T, M> IntoSnippet<(NotSnippetBundleMarker, (Vec<T>, M))> for Vec<T>
where
	T: 'static + Send + Sync + IntoSnippet<M>,
{
	fn into_snippet(self) -> impl Bundle {
		Children::spawn(SpawnIter(
			self.into_iter().map(|item| item.into_snippet()),
		))
	}
}

macro_rules! impl_into_snippet_tuple {
	($(($T:ident, $t:ident, $M:ident)),*) => {
		impl<$($T, $M),*> IntoSnippet<(SnippetTupleMarker, ($($M,)*))> for ($($T,)*)
		where
			$($T: IntoSnippet<(NotSnippetBundleMarker, $M)>,)*
		{
			fn into_snippet(self) -> impl Bundle {
				let ($($t,)*) = self;
				($($t.into_snippet(),)*)
			}
		}
	}
}

all_tuples!(impl_into_snippet_tuple, 2, 15, T, t, M);

/// Marks a `#[template]` function-component data struct: a build-subtree
/// [`Template`](Template) that the `#[template]` derive implements.
///
/// This is the discriminator that lets [`IntoSnippetBundle`] dispatch a spread
/// or an uppercase tag between "insert as a component/bundle" and "build as a
/// template" without overlap. A reflect-patch [`Component`] does not implement
/// it (Bevy's blanket `Template for T: Clone + Unpin` makes every `Clone`
/// component a [`Template`] too, so that bound alone cannot discriminate); only
/// a `#[template]` struct does, because it opts out of `Unpin` via
/// `subtree_template!` and supplies its own build.
pub trait BuildTemplate:
	'static + Send + Sync + Clone + Template<Output = ()>
{
}

/// Dispatch an uppercase tag or a bare-`{..}` spread into a [`Bundle`].
///
/// The `rsx!` macro cannot know whether `<Foo a=x/>` resolves to a
/// [`Component`] or a build-subtree [`Template`](Template), so it lowers both as
/// assignments over `Foo::default()` (`props.a = x.into_prop()`) and
/// dispatches the result here:
///
/// - a [`Bundle`] (a patched-over-default reflect [`Component`], a tuple, or a
///   helper like [`attr`](crate::prelude::attr)) is inserted onto the entity;
/// - a [`BuildTemplate`] (a `#[template]` function component) builds its subtree
///   into the entity, carrying its
///   [`SlotTarget`](crate::prelude::SlotTarget) markers for the walker.
///
/// `Option<T>` composes for free, so `{field}` with `field: Option<FieldRef>`
/// works.
pub trait IntoSnippetBundle<M> {
	/// Lift into a bundle that inserts the component/bundle or builds the
	/// template.
	fn into_snippet_bundle(self) -> impl Bundle;
}

/// Marker for the [`Bundle`] (component/tuple/helper) insert dispatch.
pub struct SnippetBundleSpreadMarker;
/// Marker for the build-subtree [`BuildTemplate`] dispatch.
pub struct SnippetBuildTemplateMarker;
/// Marker for the [`Option`] spread dispatch.
pub struct SnippetOptionSpreadMarker;

/// A [`Bundle`] tag/spread inserts itself onto the entity (last-write-wins, so a
/// duplicate component compose is the patch the author intends).
impl<B: Bundle> IntoSnippetBundle<SnippetBundleSpreadMarker> for B {
	fn into_snippet_bundle(self) -> impl Bundle { self }
}

/// A build-subtree template builds into the entity without firing the root
/// lifecycle: the surrounding `spawn_template` owns slot resolution and
/// lifecycle across the whole tree, save the content a body leaves for an
/// inner expansion built onto the same entity, routed as it builds.
impl<T: BuildTemplate> IntoSnippetBundle<SnippetBuildTemplateMarker> for T {
	fn into_snippet_bundle(self) -> impl Bundle {
		OnSpawnClone::new(move |entity| {
			let template = self.clone();
			// build the template's subtree into this entity; a build failure rides
			// `TemplateError` so it surfaces through the root's `Ready`.
			if let Err(error) = build_nested_template(entity, &template) {
				entity.insert(TemplateError::new(error));
			}
		})
	}
}

/// `Option<T>` spreads its inner component/template when present, nothing when
/// absent. This is what makes `{field}` work for `field: Option<FieldRef>`.
impl<T, M> IntoSnippetBundle<(SnippetOptionSpreadMarker, M)> for Option<T>
where
	T: 'static + Send + Sync + IntoSnippetBundle<M>,
{
	fn into_snippet_bundle(self) -> impl Bundle {
		OnSpawn::insert_option(self.map(|item| item.into_snippet_bundle()))
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	fn is_snippet<M>(_: impl IntoSnippet<M>) {}

	#[crate::test]
	fn lifts_markup_values() {
		// pass-through bundle
		is_snippet(Name::new("hi"));
		// primitives via Into<Value>
		is_snippet("hello");
		is_snippet(String::from("hello"));
		is_snippet(42_i32);
		is_snippet(true);
		// children list
		is_snippet(vec!["a", "b", "c"]);
		// tuple
		is_snippet((1_i32, "two"));
		// optional component
		is_snippet(Some(Name::new("name")));
		is_snippet(None::<Name>);
	}
}
