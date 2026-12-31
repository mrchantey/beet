//! An extractor declares the params it reads by taking them.
//!
//! An `#[action]` taking `#[param]` arguments, a `Params<T>` or an
//! [`AnyParams`] lands its [`ParamsDeclaration`] in one of two lists on its
//! entity, chosen by its [`ParamsScope`]: [`RouteParams`] for a plain action,
//! read by the route it sits on, and [`SubtreeParams`] for middleware and
//! servers, read by every route beneath them. An extractor that is not an
//! action declares from its plugin with the [`Installer`]
//! [`declare_on`](SubtreeParams::declare_on).
use super::*;
use beet_core::prelude::*;
use bevy::reflect::TypeInfo;
use bevy::reflect::Typed;
use core::any::TypeId;

/// The params the extractors on a route entity, or on one of its steps,
/// declare: read by that route alone, see the [module](self) docs.
///
/// Derived from the extractors rather than authored, so never `Reflect`: each
/// extractor's hook rebuilds it on a scene load.
#[derive(Debug, Default, Clone, PartialEq, Deref, Component)]
pub struct RouteParams(Vec<ParamsDeclaration>);

/// The params the middleware and servers on an entity declare: read by every
/// route in the subtree it heads, see the [module](self) docs.
///
/// Derived from the extractors rather than authored, so never `Reflect`, see
/// [`RouteParams`].
#[derive(Debug, Default, Clone, PartialEq, Deref, Component)]
pub struct SubtreeParams(Vec<ParamsDeclaration>);

/// Which list a [`ParamsDeclaration`] lands in, and so which routes it
/// reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParamsScope {
	/// The route the extractor sits on, or runs as a step of: [`RouteParams`].
	Route,
	/// Every route at or beneath the extractor: [`SubtreeParams`].
	Subtree,
}

/// The params one extractor takes: its short type name, the
/// [`ParamContract`] of each params group it reads, and whether it takes any
/// param ([`AnyParams`]), so a request validates against it without running
/// it ([`validate`](Self::validate)).
#[derive(Debug, Clone, PartialEq, Get)]
pub struct ParamsDeclaration {
	/// The extractor's short type name, ie `CliServer`.
	name: SmolStr,
	/// The contract of each params group the extractor reads, in declaration
	/// order: one per struct, or one built from data.
	contracts: Vec<ParamContract>,
	/// Whether the extractor takes any param, see [`AnyParams`].
	#[get(copy)]
	takes_any: bool,
	/// Whether a Rust type declares the params, so its author may take one
	/// from the path instead.
	#[get(copy)]
	is_typed: bool,
	/// The keys of the inputs a capture the scene names may supply, see
	/// [`with_capture`](Self::with_capture).
	capturable: Vec<SmolStr>,
}

impl ParamsDeclaration {
	/// The params `T` declares, read by `Extractor`: a struct, or a tuple of
	/// structs, an [`AnyParams`] member marking the extractor as taking any.
	///
	/// ## Panics
	///
	/// Panics if `T` is not a struct or tuple of structs, or declares no
	/// contract ([`ParamContract::of`]), the route author's error, surfaced
	/// as the extractor declares itself.
	pub fn new<Extractor: ?Sized, T: Typed>() -> Self {
		let mut declaration = Self {
			name: TypeName::of::<Extractor>().short(),
			contracts: Vec::new(),
			takes_any: false,
			is_typed: true,
			capturable: Vec::new(),
		};
		declaration.read(T::type_info()).unwrap_or_else(|err| {
			panic!(
				"`{}` declares no params contract: {err}",
				T::type_info().type_path()
			)
		});
		declaration
	}

	/// Add the groups the declared `type_info` reads: itself for a struct,
	/// each member of a tuple, recursively, an [`AnyParams`] taking any.
	fn read(&mut self, type_info: &'static TypeInfo) -> Result {
		match type_info {
			_ if AnyParams::is(type_info) => self.takes_any = true,
			TypeInfo::Tuple(info) => {
				for field in info.iter() {
					self.read(field.type_info().ok_or_else(|| {
						bevyhow!("a tuple member has no type info")
					})?)?;
				}
			}
			_ => self.contracts.push(ParamContract::of_info(type_info)?),
		}
		Ok(())
	}

	/// The params an extractor built from data takes, ie an
	/// `ExchangeGroup`'s force flag, under `name`.
	pub fn named(
		name: impl Into<SmolStr>,
		fields: impl IntoIterator<Item = ParamField>,
		takes_any: bool,
	) -> Self {
		Self {
			name: name.into(),
			contracts: vec![ParamContract::new(fields)],
			takes_any,
			is_typed: false,
			capturable: Vec::new(),
		}
	}

	/// Every param the extractor takes, in declaration order.
	pub fn fields(&self) -> impl Iterator<Item = &ParamField> {
		self.contracts
			.iter()
			.flat_map(|contract| contract.fields().iter())
	}

	/// The path params the extractor takes ([`ParamField::path`]), in
	/// declaration order, which is the order a route's pattern holds them.
	pub fn path_params(&self) -> impl Iterator<Item = &ParamField> {
		self.fields().filter(|field| field.path().is_some())
	}

	/// This declaration on a route whose scene captures `name` under
	/// `modifier`: a [`capturable`](Self::with_capturable) input of that name
	/// is the capture's value there, a path param rather than a flag. A
	/// document is mounted by the scene naming the route, so the two agree on
	/// a name as a template and its caller do, where an extractor in Rust
	/// declares its captures itself and is left as it is.
	///
	/// ## Errors
	///
	/// Errors where the input is pinned or cannot be read from such a capture,
	/// see [`ParamContract::capture`].
	pub fn with_capture(
		mut self,
		name: &str,
		modifier: PathPatternModifier,
	) -> Result<Self> {
		if self
			.capturable
			.iter()
			.any(|key| field_name_ext::same_key(key, name))
		{
			for contract in &mut self.contracts {
				contract.capture(name, modifier)?;
			}
		}
		self.xok()
	}

	/// Whether the dotted request `key` reaches a value one of the
	/// extractor's contracts pins, which the request may never set.
	pub fn pins(&self, key: &str) -> bool {
		self.contracts
			.iter()
			.any(|contract| contract.pinned(key).is_some())
	}

	/// Read `params` and `captures` as the extractor would, building
	/// nothing: every occurrence decoded by its param, and with `complete`
	/// every required param present, a path param being the route match's to
	/// supply. Every problem across the extractor's groups is one
	/// [`ParamError`], in occurrence order per group.
	pub fn validate(
		&self,
		params: &RequestParams,
		captures: &PathCaptures,
		complete: bool,
	) -> Result<(), ParamError> {
		let issues = self
			.contracts
			.iter()
			.filter_map(|contract| {
				contract
					.resolver()
					.with_captures(captures)
					.with_defaults(complete)
					.with_complete(complete)
					.resolve(params)
					.err()
			})
			.flat_map(|err| err.issues().to_vec())
			.filter(|issue| !issue.is_missing_path())
			.collect();
		match ParamError::from_issues(issues) {
			Some(err) => Err(err),
			None => Ok(()),
		}
	}

	/// The params `contract` declares, read under `name` by what a document
	/// declares, ie a [`RecordParams`] over its collection's fields.
	pub fn of_contract(
		name: impl Into<SmolStr>,
		contract: ParamContract,
	) -> Self {
		Self {
			name: name.into(),
			contracts: vec![contract],
			takes_any: false,
			is_typed: false,
			capturable: Vec::new(),
		}
	}

	/// This declaration with the inputs `keys` name readable from a capture
	/// too, ie those of a [`RequestProps`], which resolves the route's
	/// captures beside its params.
	pub fn with_capturable(
		mut self,
		keys: impl IntoIterator<Item = SmolStr>,
	) -> Self {
		self.capturable.extend(keys);
		self
	}

	/// A declaration of nothing, by `Extractor`.
	pub fn empty<Extractor: ?Sized>() -> Self {
		Self::named(TypeName::of::<Extractor>().short(), [], false)
	}

	/// Whether this declares no param and does not take any.
	pub fn is_empty(&self) -> bool {
		self.fields().next().is_none() && !self.takes_any
	}

	/// This declaration with `other`'s params added, keeping this name.
	pub fn with(mut self, other: Self) -> Self {
		self.is_typed |= other.is_typed;
		self.capturable.extend(other.capturable);
		self.contracts.extend(other.contracts);
		self.takes_any |= other.takes_any;
		self
	}
}

/// The identical API of both scope lists, one per `$scope`.
macro_rules! scope_list {
	($list:ident, $scope:literal) => {
		impl $list {
			/// The list holding `T`'s params read by `T`, for an extractor
			/// declared by hand, ie a closure route in a test.
			pub fn new<T: Typed>() -> Self {
				Self(vec![ParamsDeclaration::new::<T, T>()])
			}

			/// Add `declaration`, replacing an earlier one by the same
			/// extractor in place, so a hook re-run on a scene load lists the
			/// extractor once.
			pub fn push(&mut self, declaration: ParamsDeclaration) {
				match self
					.0
					.iter_mut()
					.find(|existing| existing.name == declaration.name)
				{
					Some(existing) => *existing = declaration,
					None => self.0.push(declaration),
				}
			}

			#[doc = concat!(
												"The `on_add` hook declaring that `Extractor` reads `T` at ",
												$scope,
												" scope, see [`push_on`](Self::push_on)."
											)]
			pub fn declare<Extractor: Component, T: Typed>(
				mut world: DeferredWorld,
				cx: HookContext,
			) {
				Self::queue_push(
					&mut world.commands(),
					cx.entity,
					ParamsDeclaration::new::<Extractor, T>(),
				);
			}

			#[doc = concat!(
												"The [`Installer`] declaring that `Extractor` reads `T` at ",
												$scope,
												" scope, on every entity `Extractor` is inserted on: the \
				 declaration of an extractor that is not an `#[action]`, ie a \
				 server, made by the plugin registering it."
											)]
			pub fn declare_on<Extractor: Component, T: Typed>()
			-> impl Installer {
				Self::declare_on_with::<Extractor>(ParamsDeclaration::new::<
					Extractor,
					T,
				>())
			}

			/// [`declare_on`](Self::declare_on) with an explicit
			/// `declaration`, for params read by something named apart from
			/// the component it lands with, ie the color scheme `PageClasses`
			/// reads beneath a `Layout`.
			pub fn declare_on_with<Extractor: Component>(
				declaration: ParamsDeclaration,
			) -> impl Installer {
				move |app: &mut App| {
					app.add_observer(
						move |ev: On<Insert<Extractor>>,
						      mut commands: Commands| {
							Self::queue_push(
								&mut commands,
								ev.entity,
								declaration.clone(),
							);
						},
					);
				}
			}

			/// Push `declaration` into the list on `entity` now.
			///
			/// The list is taken off the entity and *re-inserted* rather than
			/// mutated in place (as beet_router's `MiddlewareList::on_add`
			/// does), so `On<Insert<..>>` fires for every declaration rather
			/// than only the first: the route tree rebuilds on that insert, and
			/// a step's declaration landing after its route joined the tree
			/// would otherwise go unlisted. One the list holds already leaves
			/// it as it is, so declaring again what did not change rebuilds
			/// nothing.
			fn push_on(
				entity: &mut EntityWorldMut,
				declaration: ParamsDeclaration,
			) {
				if entity
					.get::<Self>()
					.is_some_and(|list| list.0.contains(&declaration))
				{
					return;
				}
				let mut list = entity.take::<Self>().unwrap_or_default();
				list.push(declaration);
				entity.insert(list);
			}

			/// Remove the declaration by the extractor `name` from the list
			/// on `entity`, re-inserted as [`push_on`](Self::push_on) does
			/// so the route tree rebuilds, or left as it is where it holds none.
			fn retract_on(entity: &mut EntityWorldMut, name: &str) {
				if !entity.get::<Self>().is_some_and(|list| {
					list.0.iter().any(|existing| existing.name == name)
				}) {
					return;
				}
				let mut list = entity.take::<Self>().unwrap_or_default();
				list.0.retain(|existing| existing.name != name);
				entity.insert(list);
			}

			/// Queue [`push_on`](Self::push_on) for `entity`, tolerating its
			/// despawn before the flush.
			fn queue_push(
				commands: &mut Commands,
				entity: Entity,
				declaration: ParamsDeclaration,
			) {
				commands.queue(move |world: &mut World| {
					if let Ok(mut entity) = world.get_entity_mut(entity) {
						Self::push_on(&mut entity, declaration);
					}
				});
			}
		}
	};
}

scope_list!(RouteParams, "route");
scope_list!(SubtreeParams, "subtree");

impl ParamsScope {
	/// Push `declaration` into the list this scope names on `entity` now, ie
	/// from a bundle effect.
	pub fn push(
		self,
		entity: &mut EntityWorldMut,
		declaration: ParamsDeclaration,
	) {
		match self {
			Self::Route => RouteParams::push_on(entity, declaration),
			Self::Subtree => SubtreeParams::push_on(entity, declaration),
		}
	}

	/// Remove the declaration by the extractor `name` from the list this
	/// scope names on `entity` now, ie where what it reads went away.
	pub fn retract(self, entity: &mut EntityWorldMut, name: &str) {
		match self {
			Self::Route => RouteParams::retract_on(entity, name),
			Self::Subtree => SubtreeParams::retract_on(entity, name),
		}
	}

	/// Queue `declaration` into the list this scope names on `entity`, ie
	/// from a component hook.
	pub fn queue_push(
		self,
		commands: &mut Commands,
		entity: Entity,
		declaration: ParamsDeclaration,
	) {
		match self {
			Self::Route => {
				RouteParams::queue_push(commands, entity, declaration)
			}
			Self::Subtree => {
				SubtreeParams::queue_push(commands, entity, declaration)
			}
		}
	}
}

/// A params group, parsed off the request through its reflected fields.
///
/// As an `#[action]` argument, `entry: Params<EntryParams>`, it is read and
/// declared before the body runs, beside any inline `#[param]` arguments. As a
/// route's input, `ActionContext<Params<T>>`, its `FromRequest` conversion
/// reads and declares it the same way.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # use beet_action::prelude::*;
/// # // inside beet_net the macro names it `crate`
/// # use beet_net::prelude;
/// # fn main() {}
/// #[derive(Reflect)]
/// struct Verbosity {
/// 	/// Print the whole story.
/// 	verbose: bool,
/// }
///
/// #[action]
/// #[derive(Default, Clone, Component, Reflect)]
/// async fn Tell(verbosity: Params<Verbosity>) -> Result<String> {
/// 	Ok(verbosity.verbose.to_string())
/// }
/// ```
#[derive(Debug, Clone, Deref, DerefMut, TypePath)]
#[cfg_attr(feature = "serde", derive(serde::Serialize), serde(transparent))]
pub struct Params<T>(pub T);

impl<T: FromReflect + Typed> FromRequestMeta<Self> for Params<T> {
	fn from_request_meta(request: &RequestMeta) -> Result<Self> {
		request.parse_params::<T>().map(Self)
	}

	fn params() -> ParamsDeclaration { ParamsDeclaration::new::<Self, T>() }
}

/// Every param a request carries. An extractor taking it, ie an `#[action]`
/// argument `any: AnyParams`, takes any param, so a strict url space refuses
/// nothing on its route.
///
/// Reflects as an opaque value so it may sit in a declared tuple, where it
/// declares no param of its own.
#[derive(Debug, Default, Clone, PartialEq, Deref, Reflect)]
#[reflect(opaque)]
pub struct AnyParams(RequestParams);

impl AnyParams {
	/// The request's params less every one `pattern` declares, in order and
	/// each input untouched, for a route forwarding only what nothing on its
	/// path names.
	pub fn undeclared(&self, pattern: &ParamsPattern) -> RequestParams {
		let mut params = self.0.clone();
		params.retain(|entry| !pattern.declares_flag(&entry.key));
		params
	}

	/// Whether a reflected type is [`AnyParams`], which a declared tuple may
	/// hold.
	pub(crate) fn is(type_info: &TypeInfo) -> bool {
		type_info.type_id() == TypeId::of::<Self>()
	}
}

impl From<&RequestParts> for AnyParams {
	fn from(parts: &RequestParts) -> Self { Self(parts.params().clone()) }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[derive(Reflect)]
	#[allow(dead_code)]
	struct VerboseParams {
		verbose: bool,
	}

	#[derive(Reflect)]
	#[allow(dead_code)]
	struct DeployParams {
		elevated: bool,
	}

	/// Stands in for middleware declaring the params it reads.
	#[derive(Component)]
	#[component(on_add = SubtreeParams::declare::<VerboseLogger, VerboseParams>)]
	struct VerboseLogger;

	/// Stands in for a second extractor on the same entity.
	#[derive(Component)]
	#[component(on_add = SubtreeParams::declare::<Gate, DeployParams>)]
	struct Gate;

	/// The list is inserted again as it changes, what rebuilds the route tree,
	/// and left alone by a declaration or a retraction changing nothing.
	#[beet_core::test]
	fn inserts_a_list_that_changed() {
		let mut world = World::new();
		let inserts = Store::<usize>::default();
		let counted = inserts.clone();
		world.add_observer(move |_: On<Insert<RouteParams>>| {
			counted.set(counted.get() + 1);
		});
		let mut entity = world.spawn_empty();
		let verbose = ParamsDeclaration::new::<Gate, VerboseParams>();
		let mut declare = |declaration: &ParamsDeclaration| {
			ParamsScope::Route.push(&mut entity, declaration.clone());
			inserts.get()
		};
		declare(&verbose).xpect_eq(1);
		declare(&verbose).xpect_eq(1);
		declare(&ParamsDeclaration::new::<Gate, DeployParams>()).xpect_eq(2);
		ParamsScope::Route.retract(&mut entity, "Absent");
		inserts.get().xpect_eq(2);
		ParamsScope::Route.retract(&mut entity, verbose.name());
		inserts.get().xpect_eq(3);
	}

	fn names(world: &World, entity: Entity) -> Vec<SmolStr> {
		world
			.entity(entity)
			.get::<SubtreeParams>()
			.unwrap()
			.iter()
			.map(|declaration| declaration.name().clone())
			.collect()
	}

	/// Two extractors on one entity are both listed, and a repeated hook lists
	/// its extractor once.
	#[beet_core::test]
	fn pushes_each_extractor_once() {
		let mut world = World::new();
		let entity = world.spawn((VerboseLogger, Gate)).flush();
		names(&world, entity).xpect_eq(vec![
			SmolStr::new("VerboseLogger"),
			SmolStr::new("Gate"),
		]);
		world.entity_mut(entity).remove::<VerboseLogger>();
		world.entity_mut(entity).insert(VerboseLogger);
		world.flush();
		names(&world, entity).len().xpect_eq(2);
	}

	/// An [`AnyParams`] member declares nothing of its own and marks the
	/// extractor as taking any param.
	#[beet_core::test]
	fn any_params_takes_any() {
		let declaration =
			ParamsDeclaration::new::<Gate, (DeployParams, AnyParams)>();
		declaration.takes_any().xpect_true();
		declaration
			.fields()
			.map(ParamField::key)
			.collect::<Vec<_>>()
			.xpect_eq(vec!["elevated"]);
	}

	/// An extractor that is not an action declares from its plugin, landing on
	/// every entity it is inserted on.
	#[beet_core::test]
	fn declares_from_the_plugin() {
		#[derive(Component)]
		struct Server;
		let mut app = App::new();
		app.install(SubtreeParams::declare_on::<Server, VerboseParams>());
		let entity = app.world_mut().spawn(Server).flush();
		names(app.world(), entity).xpect_eq(vec![SmolStr::new("Server")]);
	}

	/// As a route input, a group parses through its reflected fields and
	/// declares them.
	#[beet_core::test]
	async fn reads_and_declares_as_an_input() {
		<Params<VerboseParams> as FromRequest<_>>::from_request(
			Request::from_cli_str("--verbose"),
		)
		.await
		.unwrap()
		.verbose
		.xpect_true();
		<Params<VerboseParams> as FromRequest<_>>::params()
			.fields()
			.map(ParamField::key)
			.collect::<Vec<_>>()
			.xpect_eq(vec!["verbose"]);
	}
}
