//! The path pattern of a route, composed from its two authors.
use crate::prelude::Router;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::archetype::Archetypes;
use bevy::ecs::component::Components;
use bevy::ecs::entity::Entities;

/// Composes the [`RoutePattern`] of a route from its two authors, each naming
/// only what it owns.
///
/// ```mermaid
/// flowchart TD
/// 	A["ancestor Route paths, up to the url space root"] --> B["the entity's own Route path"]
/// 	B --> C["the action's path params, in argument order"]
/// 	C --> D["PathPattern"]
/// ```
///
/// The scene names the route, `<Route path="secrets"><Route path="get" {SecretsGet}/></Route>`,
/// and the action declares what it captures, `#[param(path)] name: SmolStr`, so
/// the pattern is `secrets/get/:name`. A scene may capture too, for content that
/// reads it by name (`<Route path="review/:document" {ThreadRoute{..}}/>`), and
/// the two concatenate.
///
/// An entity is a route only by carrying a non-root [`PathPartial`]: path
/// params alone never make one.
#[derive(SystemParam)]
pub struct RoutePatternQuery<'w, 's> {
	ancestors: Query<'w, 's, &'static ChildOf>,
	partials: Query<'w, 's, &'static PathPartial>,
	declared: Query<'w, 's, &'static RouteParams>,
	mounts: RouteMountQuery<'w, 's>,
}

/// What is known of the path an entity is mounted at, for an error to say.
#[derive(SystemParam)]
pub(super) struct RouteMountQuery<'w, 's> {
	entities: &'w Entities,
	archetypes: &'w Archetypes,
	components: &'w Components,
	#[cfg(feature = "scene")]
	sources: beet_scene::prelude::SourceQuery<'w, 's>,
	#[cfg(all(feature = "scene", feature = "std"))]
	parents: Query<'w, 's, &'static ChildOf>,
	#[cfg(all(feature = "scene", feature = "std"))]
	pages: Query<'w, 's, &'static crate::prelude::ScenePage>,
	#[cfg(not(feature = "scene"))]
	marker: core::marker::PhantomData<&'s ()>,
}

impl RouteMountQuery<'_, '_> {
	/// What is known of the path of `entity`: the tag a document wrote it as
	/// and where, the document a page serves and what serves it, else the
	/// entity, with whatever on it requires a path.
	pub fn of(&self, entity: Entity) -> RouteMount {
		#[cfg(feature = "scene")]
		if let Some(written) = self.written(entity) {
			return RouteMount::Written(written);
		}
		#[cfg(all(feature = "scene", feature = "std"))]
		if let Ok(page) = self.pages.get(entity) {
			return RouteMount::Page {
				document: page.document.clone(),
				served_by: self
					.parents
					.iter_ancestors(entity)
					.find_map(|above| self.written(above)),
			};
		}
		RouteMount::Spawned {
			entity,
			requires: self.requires_path(entity),
		}
	}

	/// Where a document wrote `entity`, if one did.
	#[cfg(feature = "scene")]
	fn written(&self, entity: Entity) -> Option<WrittenMount> {
		WrittenMount {
			position: self.sources.position(entity)?.to_string().into(),
			tag: self.sources.tag(entity),
		}
		.xsome()
	}

	/// The component of `entity` requiring a [`PathPartial`] most directly, ie
	/// a `ClientIoRoute`, whose own path may yet have been written over.
	fn requires_path(&self, entity: Entity) -> Option<SmolStr> {
		let path = self.components.component_id::<PathPartial>()?;
		// a router requires the root of its url space, never a mount in one
		let router = self.components.component_id::<Router>();
		let archetype = self.entities.get_spawned(entity).ok()?.archetype_id;
		let requiring = self
			.archetypes
			.get(archetype)?
			.iter_components()
			.filter(|component| Some(*component) != router)
			.filter_map(|component| {
				Some((component, self.components.get_info(component)?))
			})
			.filter(|(_, info)| {
				info.required_components()
					.iter_ids()
					.any(|required| required == path)
			})
			.collect::<Vec<_>>();
		// one requiring another of them requires a path only through it
		requiring
			.iter()
			.find(|(_, info)| {
				!info.required_components().iter_ids().any(|required| {
					requiring.iter().any(|(other, _)| *other == required)
				})
			})
			.map(|(_, info)| info.name().shortname().to_string().into())
	}
}

/// Whose path a segment is part of, see [`RouteMountQuery::of`].
#[derive(Debug, Clone, PartialEq)]
pub(super) enum RouteMount {
	/// An entity a document wrote.
	#[cfg(feature = "scene")]
	Written(WrittenMount),
	/// A page of the package.
	#[cfg(all(feature = "scene", feature = "std"))]
	Page {
		/// The document it serves.
		document: FwdPath,
		/// What a document wrote to serve it, ie a `<RoutesFolder>`.
		served_by: Option<WrittenMount>,
	},
	/// An entity no document wrote, or whose document says no place.
	Spawned {
		entity: Entity,
		/// The component on it that requires a path.
		requires: Option<SmolStr>,
	},
}

/// An entity a document wrote.
#[cfg(feature = "scene")]
#[derive(Debug, Clone, PartialEq)]
pub(super) struct WrittenMount {
	/// The tag it was written as, ie `Route`.
	tag: Option<SmolStr>,
	/// Where in its document.
	position: SmolStr,
}

#[cfg(feature = "scene")]
impl core::fmt::Display for WrittenMount {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let position = &self.position;
		match &self.tag {
			Some(tag) => write!(f, "`<{tag}>` at {position}"),
			None => write!(f, "the entity at {position}"),
		}
	}
}

impl core::fmt::Display for RouteMount {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			#[cfg(feature = "scene")]
			Self::Written(written) => written.fmt(f),
			#[cfg(all(feature = "scene", feature = "std"))]
			Self::Page {
				document,
				served_by,
			} => {
				write!(f, "the page `{document}`")?;
				match served_by {
					Some(written) => write!(f, " of {written}"),
					None => Ok(()),
				}
			}
			Self::Spawned { entity, requires } => {
				write!(f, "{entity}")?;
				match requires {
					Some(name) => write!(f, " (`{name}` requires a path)"),
					None => Ok(()),
				}
			}
		}
	}
}

impl RoutePatternQuery<'_, '_> {
	/// The pattern of the route at `route`, unchecked: its errors are raised by
	/// [`RoutePattern::path`].
	pub fn of(&self, route: Entity) -> RoutePattern {
		let mut partials = Vec::new();
		for (entity, partial) in
			self.ancestors.iter_ancestors_inclusive(route).filter_map(
				|entity| Some((entity, self.partials.get(entity).ok()?)),
			) {
			// a url space root ends the walk: nothing above it prepends
			if partial.is_root {
				break;
			}
			partials.push((entity, partial));
		}
		let scene = partials.into_iter().rev().flat_map(|(entity, partial)| {
			let author = SegmentAuthor::Scene {
				path: partial
					.iter()
					.map(PathPatternSegment::to_string_annotated)
					.collect::<Vec<_>>()
					.join("/")
					.into(),
				mount: self.mounts.of(entity),
			};
			partial
				.iter()
				.map(move |segment| (segment.clone(), author.clone()))
		});
		let action = self
			.declared
			.get(route)
			.into_iter()
			.flat_map(|declared| declared.iter())
			.flat_map(|declaration| {
				declaration.path_params().filter_map(|field| {
					let segment = PathPatternSegment::dynamic(
						field.flag(),
						field.path()?,
					);
					let author =
						SegmentAuthor::Action(declaration.name().clone());
					Some((segment, author))
				})
			});
		RoutePattern {
			route,
			segments: scene.chain(action).collect(),
		}
	}
}

/// The segments of one route's path, each beside who authored it, so an error
/// names both sides of a conflict.
#[derive(Debug, Clone, PartialEq)]
pub struct RoutePattern {
	/// The route entity.
	route: Entity,
	/// Every segment in order.
	segments: Vec<(PathPatternSegment, SegmentAuthor)>,
}

/// Who authored a segment of a [`RoutePattern`].
#[derive(Debug, Clone, PartialEq)]
enum SegmentAuthor {
	/// The scene, by a [`PathPartial`] on the route or above it.
	Scene {
		/// The path it names, as authored.
		path: SmolStr,
		/// Whose path it is.
		mount: RouteMount,
	},
	/// The route's action of this name, by a `#[param(path)]` argument.
	Action(SmolStr),
}

impl core::fmt::Display for SegmentAuthor {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Scene { path, mount } => {
				write!(f, "the path `{path}` of {mount}")
			}
			Self::Action(name) => write!(f, "the action `{name}`"),
		}
	}
}

impl core::fmt::Display for RoutePattern {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "route {} at `/", self.route)?;
		for (index, (segment, _)) in self.segments.iter().enumerate() {
			if index > 0 {
				f.write_str("/")?;
			}
			f.write_str(&segment.to_string_annotated())?;
		}
		f.write_str("`")
	}
}

impl RoutePattern {
	/// The checked path pattern.
	///
	/// ## Errors
	///
	/// Errors, naming the route, its full pattern and who authored each side,
	/// where no path could tell two segments apart: a capture named twice, a
	/// segment after a greedy capture, or a required capture after an optional
	/// one.
	pub fn path(&self) -> Result<PathPattern> {
		for (index, (segment, author)) in self.segments.iter().enumerate() {
			for (earlier, earlier_author) in &self.segments[..index] {
				let (left, right) = (
					earlier.to_string_annotated(),
					segment.to_string_annotated(),
				);
				if earlier.is_greedy() {
					bevybail!(
						"{self}: `{left}` from {earlier_author} captures every remaining segment, so `{right}` from {author} can never match"
					);
				}
				if segment.is_static() || earlier.is_static() {
					continue;
				}
				if field_name_ext::same_key(earlier.name(), segment.name()) {
					bevybail!(
						"{self}: `{}` is captured twice, by `{left}` from {earlier_author} and `{right}` from {author}: a capture is declared once, by the scene or by the action",
						segment.name()
					);
				}
				if earlier.modifier().is_optional()
					&& !segment.modifier().is_optional()
				{
					bevybail!(
						"{self}: `{right}` from {author} is required after the optional `{left}` from {earlier_author}, so a path leaving `{left}` out is ambiguous"
					);
				}
			}
		}
		self.segments
			.iter()
			.map(|(segment, _)| segment.clone())
			.collect::<Vec<_>>()
			.xmap(PathPattern::from_segments)
	}

	/// `extractor`'s declaration on this route: each input of a document a
	/// capture of the scene's names is that capture's value there
	/// ([`ParamsDeclaration::with_capture`]). An action's capture is its own
	/// to read, so an input of its name is left the flag it is, and
	/// [`assert_agrees`](Self::assert_agrees) refuses the two.
	///
	/// ## Errors
	///
	/// Errors, naming the route and both sides, where the input cannot be read
	/// from the capture.
	pub(crate) fn captured(
		&self,
		entity: Entity,
		extractor: &ParamsDeclaration,
	) -> Result<ParamsDeclaration> {
		self.segments
			.iter()
			.filter(|(segment, author)| {
				!segment.is_static()
					&& matches!(author, SegmentAuthor::Scene { .. })
			})
			.try_fold(extractor.clone(), |declaration, (segment, author)| {
				declaration
					.with_capture(segment.name(), segment.modifier())
					.map_err(|err| {
						bevyhow!(
							"{self}: `{}` from {author} supplies an input of `{}` ({entity}): {err}",
							segment.to_string_annotated(),
							extractor.name(),
						)
					})
			})
	}

	/// Refuse a param of `extractor` that contradicts what this route
	/// captures.
	///
	/// ## Errors
	///
	/// Errors, naming the route, its full pattern and both sides, for:
	/// - a flag named as a capture is, which the two would both supply
	/// - a path param of middleware, whose routes each have a path of their own
	/// - a path param of a step this route does not capture, or captures with a
	///   different arity, since a step reads the route's capture and never
	///   contributes a segment
	pub(crate) fn assert_agrees(
		&self,
		entity: Entity,
		scope: ParamsScope,
		extractor: &ParamsDeclaration,
	) -> Result {
		for field in extractor.fields() {
			let name = extractor.name();
			let captured = self.segments.iter().find(|(segment, _)| {
				!segment.is_static() && field.matches(segment.name())
			});
			let Some(modifier) = field.path() else {
				if let Some((segment, author)) = captured {
					bevybail!(
						"{self}: `{}` from {author} captures `{}`, which `{name}` ({entity}) takes as a flag: {}name one of them otherwise",
						segment.to_string_annotated(),
						field.key(),
						self.path_instead(entity, scope, extractor, author)
					);
				}
				continue;
			};
			if scope == ParamsScope::Subtree {
				bevybail!(
					"{self}: `{name}` ({entity}) runs for every route beneath it, so it cannot capture {}: take it in the route's action",
					field.spelling()
				);
			}
			match captured {
				Some((segment, _)) if segment.modifier() == modifier => {}
				Some((segment, author)) => bevybail!(
					"{self}: the step `{name}` ({entity}) reads {}, which {author} captures as `{}`: a step reads the route's capture as it is",
					field.spelling(),
					segment.to_string_annotated()
				),
				None => bevybail!(
					"{self}: the step `{name}` ({entity}) reads {}, which the route does not capture: name it in the scene's `<Route path>`, or take it in the route's action",
					field.spelling()
				),
			}
		}
		Ok(())
	}

	/// How `extractor`'s author may read a flag of theirs from the path
	/// `author` already captures it in, empty where they cannot: middleware
	/// and a document capture nothing, and an action beside the one capturing
	/// it would capture it twice.
	fn path_instead(
		&self,
		entity: Entity,
		scope: ParamsScope,
		extractor: &ParamsDeclaration,
		author: &SegmentAuthor,
	) -> &'static str {
		if scope == ParamsScope::Subtree || !extractor.is_typed() {
			return "";
		}
		match (entity == self.route, author) {
			(false, _) => "take it as `#[param(path)]` in the step, or ",
			(true, SegmentAuthor::Scene { .. }) => {
				"leave it out of that path and take it as `#[param(path)]` in the route's action, or "
			}
			(true, SegmentAuthor::Action(_)) => "",
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	fn router_world() -> World { (AsyncPlugin, RouterPlugin).into_world() }

	/// Answers the record it is named.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component, Default)]
	async fn ReadName(
		/// The record.
		#[param(path)]
		name: SmolStr,
	) -> Result<MediaBytes> {
		MediaBytes::new_text(format!("name={name}")).xok()
	}

	/// Answers the record it is named, or none.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component, Default)]
	async fn ReadMaybe(
		#[param(path)] name: Option<SmolStr>,
	) -> Result<MediaBytes> {
		MediaBytes::new_text(format!("name={name:?}")).xok()
	}

	/// Answers each segment it captures.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component, Default)]
	async fn ReadParts(
		#[param(path)] parts: Vec<SmolStr>,
	) -> Result<MediaBytes> {
		MediaBytes::new_text(format!("parts={}", parts.join("|"))).xok()
	}

	/// Answers each segment it captures, or none.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component, Default)]
	async fn ReadMaybeParts(
		#[param(path)] parts: Option<Vec<SmolStr>>,
	) -> Result<MediaBytes> {
		MediaBytes::new_text(format!("parts={parts:?}")).xok()
	}

	/// Answers the rest of the path as one value.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component, Default)]
	async fn ReadRest(
		/// The target, a path or a url.
		#[param(path, rest)]
		target: String,
	) -> Result<MediaBytes> {
		MediaBytes::new_text(format!("target={target}")).xok()
	}

	/// Answers the rest of the path as one value, or none.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component, Default)]
	async fn ReadMaybeRest(
		#[param(path, rest)] target: Option<String>,
	) -> Result<MediaBytes> {
		MediaBytes::new_text(format!("target={target:?}")).xok()
	}

	/// Two captures, in argument order.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component, Default)]
	async fn ReadPost(
		#[param(path)] author: SmolStr,
		#[param(path)] post: u32,
		#[param] full: bool,
	) -> Result<MediaBytes> {
		MediaBytes::new_text(format!("{author}/{post}/{full}")).xok()
	}

	/// A step reading the capture of the route it runs for.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component, Default)]
	async fn NameStep(
		#[param(path)] name: SmolStr,
		_cx: ActionContext<Request>,
	) -> Result<Outcome<Request, Response>> {
		Fail(Response::ok_text(format!("step={name}"))).xok()
	}

	/// The annotated pattern of every route in the space of `router`.
	fn patterns(world: &World, router: Entity) -> Vec<String> {
		RouteTree::of(world, router)
			.unwrap()
			.flatten_nodes()
			.iter()
			.map(|node| node.path.annotated_path().to_string())
			.collect()
	}

	/// The error a build of `bundle` under a router raises.
	fn build_error(bundle: impl Bundle) -> String {
		let mut world = router_world();
		RaisedErrors::record(&mut world);
		world.spawn((Router, bundle)).flush();
		RaisedErrors::take_one()
	}

	/// The error a build of `markup` under a router raises.
	#[cfg(feature = "scene")]
	fn markup_error(markup: &str) -> String {
		let mut world = router_world();
		RaisedErrors::record(&mut world);
		let registry = world.resource::<AppTypeRegistry>().clone();
		registry.write().register::<ReadName>();
		registry.write().register::<SelfMounted>();
		ParseContext::new(
			&mut world.spawn_empty(),
			&MediaBytes::new_bsx(format!("<Router>\n{markup}</Router>")),
		)
		.with_path(FwdPath::new("main.bsx").unwrap())
		.parse()
		.unwrap();
		world.flush();
		RaisedErrors::take_one()
	}

	/// Requires a path, and names its own.
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component, Default)]
	#[require(PathPartial = PathPartial::new("get/:name"))]
	struct SelfMounted;

	async fn ask(world: &mut World, router: Entity, args: &str) -> String {
		world
			.entity_mut(router)
			.exchange(Request::from_cli_str(args).with_accept(MediaType::Text))
			.await
			.unwrap_str()
			.await
	}

	/// The scene's segments, then the action's, in argument order: under a
	/// static name, a scene's own capture, the segments above, and never past
	/// the root of the url space.
	#[beet_core::test]
	async fn composes_the_scene_then_the_action() {
		let mut world = router_world();
		let router = world
			.spawn((PathPartial::new("outside"), children![(
				Router,
				children![
					route::new("get", ReadName),
					route::new("users/:user", ReadName),
					(PathPartial::new("tools"), children![(
						PathPartial::new("nested"),
						children![route::new("post", ReadPost)]
					)]),
				]
			)]))
			.flush();
		let router = world.entity(router).get::<Children>().unwrap()[0];
		patterns(&world, router).xpect_eq(vec![
			"get/:name",
			"tools/nested/post/:author/:post",
			"users/:user/:name",
		]);
		ask(&mut world, router, "users/ada/first")
			.await
			.xpect_eq("name=first");
		ask(&mut world, router, "tools/nested/post/ada/7 --full")
			.await
			.xpect_eq("ada/7/true");
	}

	/// Each kind of path param, read end to end.
	#[beet_core::test]
	async fn every_arity_reads_through_a_router() {
		let mut world = router_world();
		let router = world
			.spawn((Router, children![
				route::new("one", ReadName),
				route::new("maybe", ReadMaybe),
				route::new("parts", ReadParts),
				route::new("maybe-parts", ReadMaybeParts),
				route::new("rest", ReadRest),
				route::new("maybe-rest", ReadMaybeRest),
			]))
			.flush();
		patterns(&world, router).xpect_eq(vec![
			"maybe/:name?",
			"maybe-parts/*parts?",
			"maybe-rest/*target?",
			"one/:name",
			"parts/*parts",
			"rest/*target",
		]);
		for (args, expected) in [
			("one ada", "name=ada"),
			("maybe", "name=None"),
			("maybe ada", "name=Some(\"ada\")"),
			("parts a b/c", "parts=a|b|c"),
			("maybe-parts", "parts=None"),
			("maybe-parts a b", "parts=Some([\"a\", \"b\"])"),
			(
				"rest examples/site/main.bsx",
				"target=examples/site/main.bsx",
			),
			("rest http://host/docs", "target=http://host/docs"),
			("rest /etc/beet/main.bsx", "target=/etc/beet/main.bsx"),
			("maybe-rest", "target=None"),
			(
				"maybe-rest http://host/docs",
				"target=Some(\"http://host/docs\")",
			),
		] {
			ask(&mut world, router, args).await.xpect_eq(expected);
		}
		// a required capture is the route's to match, so its absence is no route
		for args in ["one", "parts", "rest", "one a b"] {
			world
				.entity_mut(router)
				.exchange(Request::from_cli_str(args))
				.await
				.status()
				.xpect_eq(StatusCode::NOT_FOUND);
		}
	}

	/// REGRESSION: what an action reads never depends on where it is mounted.
	#[beet_core::test]
	async fn reads_the_same_at_any_mount() {
		let mut world = router_world();
		let router = world
			.spawn((Router, children![
				route::new("x", ReadRest),
				route::new("tools/nested/x", ReadRest),
			]))
			.flush();
		for mount in ["x", "tools/nested/x"] {
			ask(&mut world, router, &format!("{mount} http://host/docs"))
				.await
				.xpect_eq("target=http://host/docs");
		}
	}

	/// The tail lands whichever of the path and the action comes first, and a
	/// path moved after the build moves the route.
	#[beet_core::test]
	fn composes_in_any_order() {
		let mut world = router_world();
		let router = world.spawn(Router).flush();
		// the action, then its path, then its place in the tree
		let route = world.spawn(ReadName).flush();
		world.entity_mut(route).insert(PathPartial::new("late"));
		world.flush();
		world.entity_mut(route).insert(ChildOf(router));
		world.flush();
		patterns_of(&mut world, router).xpect_eq(vec!["late/:name"]);
		// the path, then the action
		let route = world
			.spawn((ChildOf(router), PathPartial::new("early")))
			.flush();
		world.entity_mut(route).insert(ReadPost);
		world.flush();
		patterns_of(&mut world, router)
			.xpect_eq(vec!["early/:author/:post", "late/:name"]);
		world.entity_mut(route).insert(PathPartial::new("moved"));
		world.flush();
		patterns_of(&mut world, router)
			.xpect_eq(vec!["late/:name", "moved/:author/:post"]);
		// no path is no route, params or not
		world.entity_mut(route).remove::<PathPartial>();
		world.flush();
		patterns_of(&mut world, router).xpect_eq(vec!["late/:name"]);
		world.entity(route).contains::<PathPattern>().xpect_false();
	}

	/// [`patterns`], once the deferred reparents settle as an app's update
	/// settles them.
	fn patterns_of(world: &mut World, router: Entity) -> Vec<String> {
		world
			.run_system_cached_with::<_, Result, _, _>(
				RouteTree::rebuild,
				router,
			)
			.unwrap()
			.unwrap();
		world.flush();
		patterns(world, router)
	}

	/// A document's routes compose as it loads, and again as it reloads.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn composes_in_a_loaded_scene() {
		let mut world = router_world();
		world
			.resource_mut::<AppTypeRegistry>()
			.write()
			.register::<ReadName>();
		let mut load = |markup: &str| {
			let body = BsxParser::body(&world, markup).unwrap();
			let router = world.spawn_template(body).unwrap().id();
			world.flush();
			let found = patterns(&world, router);
			world.entity_mut(router).despawn();
			world.flush();
			found
		};
		let markup = r#"<Router><Route path="a"><Route path="get" {ReadName}/></Route></Router>"#;
		load(markup).xpect_eq(vec!["a/get/:name"]);
		load(markup).xpect_eq(vec!["a/get/:name"]);
		load(&markup.replace("\"get\"", "\"read/:kind\""))
			.xpect_eq(vec!["a/read/:kind/:name"]);
	}

	/// a) a capture named twice, by the scene alone or by both sides.
	#[beet_core::test]
	fn a_capture_named_twice_is_refused() {
		build_error(children![route::new("get/:name", ReadName)])
			.xpect_contains("`/get/:name/:name`")
			.xpect_contains("`name` is captured twice")
			.xpect_contains("`:name` from the path `get/:name` of ")
			.xpect_contains("ReadName");
		build_error(children![(PathPartial::new(":id"), children![
			route::new("get/:id", ReadName)
		])])
		.xpect_contains("`id` is captured twice")
		.xpect_contains("the path `:id` of ")
		.xpect_contains("the path `get/:id` of ");
	}

	/// b) nothing follows a greedy capture.
	#[beet_core::test]
	fn a_segment_after_a_greedy_capture_is_refused() {
		build_error(children![route::new("docs/*rest", ReadName)])
			.xpect_contains("`/docs/*rest/:name`")
			.xpect_contains("`*rest` from the path `docs/*rest` of ")
			.xpect_contains("`:name` from the action")
			.xpect_contains("ReadName");
	}

	/// c) a required capture never follows an optional one.
	#[beet_core::test]
	fn a_required_capture_after_an_optional_one_is_refused() {
		build_error(children![route::new("docs/:lang?", ReadName)])
			.xpect_contains("`:name` from the action")
			.xpect_contains(
				"required after the optional `:lang?` from the path `docs/:lang?` of ",
			);
	}

	/// The flag a step, a middleware or the route itself takes.
	#[derive(Reflect)]
	#[allow(dead_code)]
	struct NameFlag {
		name: String,
	}

	/// d) a capture is never also a flag, whoever declares it, and the refusal
	/// names both authors and advises only what the flag's author can do.
	#[beet_core::test]
	fn a_capture_that_is_also_a_flag_is_refused() {
		for (error, author, advice) in [
			// the route's own
			(
				build_error(children![(
					route::new("get", ReadName),
					RouteParams::new::<NameFlag>()
				)]),
				"from the action `ReadName`",
				"flag: name one of them otherwise",
			),
			// a step's
			(
				build_error(children![(
					route::new("get", ReadName),
					children![RouteParams::new::<NameFlag>()]
				)]),
				"from the action `ReadName`",
				"flag: take it as `#[param(path)]` in the step, or name one of them otherwise",
			),
			// the middleware's above
			(
				build_error((SubtreeParams::new::<NameFlag>(), children![
					route::new("get", ReadName)
				])),
				"from the action `ReadName`",
				"flag: name one of them otherwise",
			),
			// a scene's capture
			(
				build_error(children![(
					route::new("get/:name", ReadMaybeRest),
					RouteParams::new::<NameFlag>()
				)]),
				"from the path `get/:name` of ",
				"flag: leave it out of that path and take it as `#[param(path)]` in the route's action, or name one of them otherwise",
			),
		] {
			error
				.xpect_contains(author)
				.xpect_contains("captures `name`, which `NameFlag`")
				.xpect_contains(advice);
		}
	}

	/// An error names whose path it is and never guesses who gave it: the tag
	/// a document wrote and where, whatever on it requires a path, else the
	/// entity.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn a_refusal_names_whose_path_it_is() {
		for (markup, whose) in [
			(
				r#"<Route path="get/:name" {ReadName}/>"#,
				"the path `get/:name` of `<Route>` at main.bsx:2:1",
			),
			// the scene's path stands over the one the component requires
			(
				r#"<Route path="read/:name" {SelfMounted} {ReadName}/>"#,
				"the path `read/:name` of `<Route>` at main.bsx:2:1",
			),
			(
				"<SelfMounted {ReadName}/>",
				"the path `get/:name` of `<SelfMounted>` at main.bsx:2:1",
			),
		] {
			markup_error(markup).xpect_contains(whose);
		}
		build_error(children![(SelfMounted, ReadName)])
			.xpect_contains("the path `get/:name` of ")
			.xpect_contains("(`SelfMounted` requires a path)");
	}

	/// A capture the route's action declares is that action's own, never an
	/// input of the document shown there.
	#[beet_core::test]
	fn an_actions_capture_is_no_input() {
		let mut world = router_world();
		RaisedErrors::record(&mut world);
		let router = world.spawn(Router).id();
		let mut route =
			world.spawn((ChildOf(router), PathPartial::new("get"), ReadName));
		ParamsScope::Route.push(
			&mut route,
			ParamsDeclaration::named(
				RequestProps::NAME,
				[ParamField::of_type::<SmolStr>("name").unwrap()],
				false,
			)
			.with_capturable(["name".into()]),
		);
		world.flush();
		RaisedErrors::take_one()
			.xpect_contains("captures `name`, which `RequestProps`")
			.xpect_contains("takes as a flag");
	}

	/// e) a step reads the route's capture, never adding one.
	#[beet_core::test]
	async fn a_step_reads_the_routes_capture() {
		build_error(children![(
			PathPartial::new("run"),
			ExchangeSequence,
			children![NameStep]
		)])
		.xpect_contains("NameStep")
		.xpect_contains("`:name`")
		.xpect_contains("the route does not capture");
		build_error(children![(
			PathPartial::new("run/*name"),
			ExchangeSequence,
			children![NameStep]
		)])
		.xpect_contains("NameStep")
		.xpect_contains("captures as `*name`")
		.xpect_contains("which the path `run/*name` of ");
		let mut world = router_world();
		let router = world
			.spawn((Router, children![(
				PathPartial::new("run/:name"),
				ExchangeSequence,
				children![NameStep]
			)]))
			.flush();
		patterns(&world, router).xpect_eq(vec!["run/:name"]);
		ask(&mut world, router, "run ada")
			.await
			.xpect_eq("step=ada");
	}

	/// A member a [`RunGroup`] runs reads the route's capture, and adds none
	/// wherever it is enrolled from.
	#[beet_core::test]
	async fn a_member_reads_the_routes_capture() {
		let mut world = router_world();
		let router = world.spawn(Router).id();
		let group = world.spawn((ChildOf(router), Group)).id();
		world.spawn((ChildOf(group), NameStep));
		world.spawn((
			ChildOf(router),
			PathPartial::new("run/:name"),
			ExchangeSequence,
			children![RunGroup::<Request, Response>::new(group)],
		));
		world.flush();
		patterns_of(&mut world, router).xpect_eq(vec!["run/:name"]);
		ask(&mut world, router, "run ada")
			.await
			.xpect_eq("step=ada");
	}

	/// A route keeps its captures through a serialized scene, whose bodies
	/// hold what was authored and never the composed pattern.
	#[cfg(all(feature = "scene", feature = "json"))]
	#[beet_core::test]
	async fn a_serialized_route_keeps_its_captures() {
		let registered = || {
			let mut world = router_world();
			world
				.resource_mut::<AppTypeRegistry>()
				.write()
				.register::<ReadName>();
			world
		};
		let mut world = registered();
		let root = world
			.spawn((Router, children![(
				PathPartial::new("in/:space"),
				children![(PathPartial::new("get"), ReadName)]
			)]))
			.flush();
		let bytes = TemplateSaver::new()
			.with_entity_tree(&world, root)
			.save(&world, MediaType::Json)
			.unwrap();

		let mut world = registered();
		let host = world.spawn(Router).flush();
		let root =
			BeetSceneRoot::load(&mut world, &bytes, Some(host)).unwrap()[0];
		world.flush();
		patterns(&world, root).xpect_eq(vec!["in/:space/get/:name"]);
		ask(&mut world, root, "in home get ada")
			.await
			.xpect_eq("name=ada");
	}

	/// A served route keeps its captures as its package reloads, the segment
	/// its author renamed read by the new name.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn a_reloaded_route_keeps_its_captures() {
		let mut world = (AsyncPlugin, RouterPlugin, |app: &mut App| {
			app.register_type::<ReadName>();
		})
			.into_world();
		let markup = r#"<Route path="in/:space/get" {ReadName}/>"#;
		let store = test_package::store(&[
			(
				"main.bsx",
				r#"<Router><Instance document="./Routes.bsx"/></Router>"#,
			),
			("Routes.bsx", markup),
		])
		.await;
		let root = test_package::load(&mut world, &store).await;
		patterns(&world, root).xpect_eq(vec!["in/:space/get/:name"]);

		store
			.insert(
				&fwd_path!("Routes.bsx"),
				markup.replace(":space", ":garden"),
			)
			.await
			.unwrap();
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::reload(&world, root, true).await
			})
			.await
			.unwrap();
		world.flush();
		patterns(&world, root).xpect_eq(vec!["in/:garden/get/:name"]);
		ask(&mut world, root, "in home get ada")
			.await
			.xpect_eq("name=ada");
	}

	/// Middleware runs for every route beneath it, so it captures none.
	#[beet_core::test]
	fn middleware_path_params_are_refused() {
		build_error((
			OnSpawn::new(|entity| {
				ParamsScope::Subtree.push(
					entity,
					ParamsDeclaration::named(
						"Audit",
						[ParamField::of_type::<SmolStr>("name")
							.unwrap()
							.with_path(PathPatternModifier::Required)],
						false,
					),
				)
			}),
			children![route::new("get", ReadName)],
		))
		.xpect_contains("`Audit`")
		.xpect_contains("cannot capture");
	}

	/// An action no request can call.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Unadapted(cx: ActionContext<u32>) -> Result<u32> { cx.input.xok() }

	/// A route whose action cannot answer a request is refused as it builds,
	/// and one with an adapter of its own is not.
	#[beet_core::test]
	fn a_route_that_cannot_answer_is_refused() {
		build_error(children![route::new("count", Unadapted)])
			.xpect_contains("`/count`")
			.xpect_contains("Unadapted")
			.xpect_contains("u32 -> u32")
			.xpect_contains("#[action(exchange)]");
		let mut world = router_world();
		let router = world
			.spawn((Router, children![route::exchange("count", Unadapted)]))
			.flush();
		patterns(&world, router).xpect_eq(vec!["count"]);
	}

	/// A path param is positional, so its name as a flag is refused in a url
	/// space of any strictness, whether or not the action takes any param.
	#[beet_core::test]
	async fn a_path_param_is_never_a_flag() {
		for strict in [false, true] {
			let mut world = router_world();
			let router = world
				.spawn((Router, children![route::new("get", ReadName)]))
				.flush();
			if strict {
				world.entity_mut(router).insert(RejectUnknownParams);
				world.flush();
			}
			let response = world
				.entity_mut(router)
				.exchange(Request::from_cli_str("get ada --name=grace"))
				.await;
			response.status().xpect_eq(StatusCode::BAD_REQUEST);
			response
				.text()
				.await
				.unwrap()
				.xpect_contains("`--name` is positional")
				.xpect_contains("`:name`")
				.xpect_contains("The record.");
			ask(&mut world, router, "get ada")
				.await
				.xpect_eq("name=ada");
		}
	}

	/// An action called with no router in front reads its path param as a
	/// param.
	#[beet_core::test]
	async fn a_direct_call_reads_a_path_param() {
		router_world()
			.spawn(ReadName)
			.call::<Request, Response>(
				Request::get("/")
					.with_param("name", "ada")
					.with_accept(MediaType::Text),
			)
			.await
			.unwrap()
			.unwrap_str()
			.await
			.xpect_eq("name=ada");
	}

	/// The tail after a `--` fills a greedy capture, the scene's or the
	/// action's, each token whole.
	#[beet_core::test]
	async fn the_tail_fills_a_greedy_capture() {
		let mut world = router_world();
		let router = world
			.spawn((Router, children![
				route::new("say", ReadRest),
				route::exchange(
					"post/main/*text",
					exchange_ext::handler(|cx| Response::ok_text(
						cx.input.captures().joined("text").unwrap_or_default()
					))
				),
				route::new("run", ReadTail),
			]))
			.flush();
		let mut say = async |args: &[&str]| {
			world
				.entity_mut(router)
				.exchange(
					Request::from_cli_args(CliArgs::parse_tokens(
						args.iter().map(|arg| SmolStr::from(*arg)),
					))
					.with_accept(MediaType::Text),
				)
				.await
				.unwrap_str()
				.await
		};
		say(&["say", "--", "--new is a flag"])
			.await
			.xpect_eq("target=--new is a flag");
		say(&["post", "main", "--", "--new is a flag"])
			.await
			.xpect_eq("--new is a flag");
		// a `/` in the tail is the text's own
		say(&["say", "--", "--a/b c"])
			.await
			.xpect_eq("target=--a/b c");
		// an action taking the tail keeps it
		say(&["run", "--", "tofu", "--plan"])
			.await
			.xpect_eq("tofu --plan");
	}

	/// A url spells its whole path, so a query never adds a segment to one: not
	/// over http, not in process, and a middleware judges the path dispatched.
	#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_query_never_fills_a_greedy_capture() {
		let assets = || {
			(Router, GuardAssets, children![route::new(
				"assets",
				ReadMaybeRest
			)])
		};
		let query = "/assets?nested-args=style.css";
		let mut world = router_world();
		let router = world.spawn(assets()).flush();
		let mut answers = vec![
			world
				.entity_mut(router)
				.exchange(Request::get(query).with_accept(MediaType::Text))
				.await
				.unwrap_str()
				.await,
		];
		let url = HttpServer::spawn_test_world(move |app, server| {
			app.add_plugins((ServerPlugin, RouterPlugin))
				.spawn((server, children![assets()]));
		})
		.await;
		answers.push(
			Request::get(format!("{url}{query}"))
				.with_accept(MediaType::Text)
				.send()
				.await
				.unwrap()
				.unwrap_str()
				.await,
		);
		answers.xpect_eq(vec!["target=None", "target=None"]);
		// a command line's tail joins the path, which the guard then judges
		ask(&mut world, router, "assets -- style.css")
			.await
			.xpect_eq("guarded assets/style.css");
	}

	/// Refuses every path but `/assets` itself.
	#[action]
	#[derive(Default, Clone, Component)]
	#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
	async fn GuardAssets(
		cx: ActionContext<(Request, Next<Request, Response>)>,
	) -> Result<Response> {
		let (request, next) = cx.take();
		match request.path().join("/").as_str() {
			"assets" => next.call(request).await,
			path => Response::ok_text(format!("guarded {path}")).xok(),
		}
	}

	/// Takes the tail after a `--` itself.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component, Default)]
	async fn ReadTail(#[param] nested_args: Vec<String>) -> Result<MediaBytes> {
		MediaBytes::new_text(nested_args.join(" ")).xok()
	}

	/// `--help` lists the captures in the pattern's order: the action's typed
	/// and described, the scene's by name.
	#[beet_core::test]
	async fn help_lists_the_captures() {
		let mut world = router_world();
		let router = world
			.spawn(((Router, HelpHandler::default()), children![route::new(
				"in/:space/get",
				ReadName
			)]))
			.flush();
		world
			.entity_mut(router)
			.exchange(
				Request::from_cli_str("in --help")
					.with_accept(MediaType::Markdown),
			)
			.await
			.unwrap_str()
			.await
			.xpect_contains("/in/:space/get/:name")
			.xpect_snapshot();
	}
}
