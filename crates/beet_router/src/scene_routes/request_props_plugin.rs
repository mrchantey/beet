//! What a [`RequestProps`] needs of the router, see [`RequestPropsPlugin`].
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Wires [`RequestProps`] into the router.
///
/// - **The request**: a use built for a request, ie a [`PrefabPage`]'s
///   template cloned for one, captures it as it is built, so its activation
///   resolves the request over its inline props.
/// - **The declarations**: the held original of such a use, the template
///   itself, declares the inputs its document's schema gives as
///   [`RouteParams`] on its own entity, a step of the route the
///   [`ParamsQuery`] collects, once the document's scene is held, so
///   `--help`, a strict url space, a route form and an agent tool see them.
#[derive(Default)]
pub struct RequestPropsPlugin;

impl Plugin for RequestPropsPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<RequestProps>()
			.add_observer(capture_request)
			.add_observer(declare_inputs);
	}
}

/// Observer: capture the request the use is built for, in place, so its
/// activation, queued behind this insert, reads it. A use built for none
/// captures none.
fn capture_request(
	ev: On<Insert<RequestProps>>,
	stack: Option<Res<RequestContextStack>>,
	mut props: Query<&mut RequestProps, Allow<Held>>,
) {
	let Ok(mut props) = props.get_mut(ev.entity) else {
		return;
	};
	let request = stack
		.as_ref()
		.and_then(|stack| stack.try_current())
		.map(|cx| PropsRequest::new(cx.parts(), cx.body().cloned()));
	props.set_request(request);
}

/// Observer: once the insert settles, declare the inputs of a held use,
/// parking on the root being built, read now since it is gone by then.
fn declare_inputs(
	ev: On<Insert<RequestProps>>,
	build_root: Option<Res<TemplateBuildRoot>>,
	mut commands: Commands,
) {
	let entity = ev.entity;
	let root = build_root.map(|root| **root).unwrap_or(entity);
	commands.queue(move |world: &mut World| {
		RequestPropsPlugin::declare(world, entity, root)
	});
}

impl RequestPropsPlugin {
	/// Declare the inputs of the use at `entity` where it is held, at once
	/// when its document's scene is held, else once it has loaded, `root`
	/// the build its load parks on and a refusal is recorded on.
	fn declare(world: &mut World, entity: Entity, root: Entity) {
		let Some((held, unheld)) = Self::holding(world, entity) else {
			return;
		};
		if !held {
			return;
		}
		let Some(document) = world
			.get::<Instance>(entity)
			.map(|instance| instance.document.clone())
		else {
			return Self::fail(
				world,
				root,
				bevyhow!(
					"`RequestProps` reads a document's fields, so it is spread on an `<Instance>`"
				),
			);
		};
		let label =
			format!("<Instance document=\"{document}\" {{RequestProps}}>");
		// a held entity is outside every query, so its package is the
		// nearest one above the template
		let linked =
			match world.with_state::<LinkedPackageQuery, _>(|packages| {
				packages.get(unheld)
			}) {
				Ok(linked) => linked,
				Err(err) => {
					return Self::fail(world, root, bevyhow!("{label}: {err}"));
				}
			};
		match linked.held(world, &document) {
			Ok(Some(prefab)) => Self::push(world, entity, root, &prefab),
			Ok(None) => {
				let guard = TemplatePending::park_on(
					world,
					root,
					PendingKind::Passive,
					label.clone(),
				);
				world.entity_mut(entity).run_async(
					move |entity: AsyncEntity| async move {
						let loaded =
							linked.prefab(&entity.world(), &document).await;
						let id = entity.id();
						entity
							.world()
							.with(move |world: &mut World| {
								match loaded {
									Ok(prefab) => {
										Self::push(world, id, root, &prefab)
									}
									Err(err) => Self::fail(
										world,
										root,
										bevyhow!("{label}: {err}"),
									),
								}
								guard.resolve(world);
							})
							.await;
					},
				);
			}
			Err(err) => Self::fail(world, root, bevyhow!("{label}: {err}")),
		}
	}

	/// Whether `entity` is held, content of a [`Prefab`], beside the nearest
	/// entity above the prefab that is not held, or `None` where it is gone.
	fn holding(world: &mut World, entity: Entity) -> Option<(bool, Entity)> {
		world.with_state::<(
			Query<&ChildOf, Allow<Held>>,
			Query<(), (With<Held>, Allow<Held>)>,
			Query<(), (With<Prefab>, Allow<Held>)>,
			Query<(), Allow<Held>>,
		), _>(|(parents, held, prefabs, alive)| {
			if !alive.contains(entity) {
				return None;
			}
			match parents
				.iter_ancestors_inclusive(entity)
				.find(|ancestor| prefabs.contains(*ancestor))
			{
				None => (false, entity),
				Some(prefab) => (
					true,
					parents
						.iter_ancestors(prefab)
						.find(|ancestor| !held.contains(*ancestor))
						.unwrap_or(prefab),
				),
			}
			.xsome()
		})
	}

	/// Push the declaration the use at `entity` makes of `prefab`'s schema,
	/// a refusal recorded on `root`.
	fn push(
		world: &mut World,
		entity: Entity,
		root: Entity,
		prefab: &InstancePrefab,
	) {
		let Ok(entity_ref) = world.get_entity(entity) else {
			return;
		};
		let (Some(props), Some(instance)) = (
			entity_ref.get::<RequestProps>().cloned(),
			entity_ref.get::<Instance>().cloned(),
		) else {
			return;
		};
		let Some(schema) = prefab.schema() else {
			return Self::fail(
				world,
				root,
				bevyhow!(
					"{} declares no field, so `RequestProps` has nothing to read",
					prefab.path()
				),
			);
		};
		let schemas = world
			.get_resource::<SchemaRegistry>()
			.cloned()
			.unwrap_or_default();
		let types = world.resource::<AppTypeRegistry>().clone();
		let types = types.read();
		let declared = props.declaration(
			SchemaResolver::new(&schemas, &types)
				.with_package(prefab.package()),
			&schema.schema,
			instance.props.as_ref(),
		);
		drop(types);
		match declared {
			Ok(declaration) => ParamsScope::Route
				.push(&mut world.entity_mut(entity), declaration),
			Err(err) => Self::fail(
				world,
				root,
				bevyhow!(
					"<Instance document=\"{}\" {{RequestProps}}>: {err}",
					instance.document
				),
			),
		}
	}

	/// Refuse the build at `root`.
	fn fail(world: &mut World, root: Entity, err: BevyError) {
		error!("{err}");
		if let Ok(mut root) = world.get_entity_mut(root)
			&& !root.contains::<TemplateError>()
		{
			root.insert(TemplateError::new(CloneError::new(err)));
		}
	}
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A card taking a title, a mode and a count.
	const CARD: &str = r##"<StringField name="title" description="The heading"/><StringField name="mode" default="auto"/><U32Field name="count" default={1}/><SchemaField name="accent" schema="org.beet.core#color" default="#000000"/><h2>{@prop:title}</h2><i>{@prop:mode}</i><b>{@prop:count}</b>"##;

	/// A runtime serving `card`, the card instanced per request under
	/// `adapter`, its router `strict` where asked.
	async fn serve(adapter: &str, strict: bool) -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let strict = match strict {
			true => " {RejectUnknownParams}",
			false => "",
		};
		let main = format!(
			r#"<Router {{HelpHandler}}{strict}><Route path="card" {{PrefabPage}}><template><Instance document="./Card" props={{{{title:"Hi", mode:"light"}}}} {{{adapter}}}/></template></Route></Router>"#
		);
		let root = test_package::load_files(&mut world, &[
			("Card.bsx", CARD),
			("main.bsx", &main),
		])
		.await;
		(world, root)
	}

	/// The response to `request`, rendered as html.
	async fn get(
		world: &mut World,
		root: Entity,
		request: Request,
	) -> Response {
		world
			.entity_mut(root)
			.exchange(
				request.with_header::<header::Accept>(vec![MediaType::Html]),
			)
			.await
	}

	async fn text(world: &mut World, root: Entity, request: Request) -> String {
		get(world, root, request).await.unwrap_str().await
	}

	/// The `400` refusing `request`.
	async fn refusal(
		world: &mut World,
		root: Entity,
		request: Request,
	) -> String {
		let err = get(world, root, request)
			.await
			.into_result()
			.await
			.unwrap_err();
		err.status_code.xpect_eq(StatusCode::BAD_REQUEST);
		err.message
	}

	#[beet_core::test]
	async fn the_request_sets_the_props() {
		let (mut world, root) = serve("RequestProps", false).await;
		text(&mut world, root, Request::get("card"))
			.await
			.xpect_contains("<h2>Hi</h2>")
			.xpect_contains("<i>light</i>")
			.xpect_contains("<b>1</b>");
		text(&mut world, root, Request::get("card?title=Yo&count=4"))
			.await
			.xpect_contains("<h2>Yo</h2>")
			.xpect_contains("<i>light</i>")
			.xpect_contains("<b>4</b>");
		// one request never reaches the next
		text(&mut world, root, Request::get("card"))
			.await
			.xpect_contains("<h2>Hi</h2>");
	}

	#[beet_core::test]
	async fn help_lists_the_inputs() {
		let (mut world, root) =
			serve(r#"RequestProps{pin:["mode"]}"#, false).await;
		text(&mut world, root, Request::from_cli_str("card --help"))
			.await
			.xpect_contains(
				"<td>title</td><td>string</td><td>no</td><td>The heading</td>",
			)
			.xpect_contains("<td>count</td>")
			.xnot()
			.xpect_contains("<td>mode</td>");
	}

	#[beet_core::test]
	async fn refuses_a_pinned_field() {
		let (mut world, root) =
			serve(r#"RequestProps{pin:["mode"]}"#, true).await;
		refusal(&mut world, root, Request::get("card?mode=dark"))
			.await
			.xpect_contains("`--mode` is pinned");
		// a strict url space knows the inputs and refuses the rest
		refusal(&mut world, root, Request::get("card?titel=x"))
			.await
			.xpect_contains("did you mean `--title`?");
		text(&mut world, root, Request::get("card?title=x"))
			.await
			.xpect_contains("<h2>x</h2>");
	}

	#[beet_core::test]
	async fn refuses_a_malformed_input() {
		let (mut world, root) = serve("RequestProps", false).await;
		refusal(&mut world, root, Request::get("card?count=many"))
			.await
			.xpect_contains("`--count` (occurrence 1, `--count=many`)");
	}

	/// A field of a named Rust type reads its authored spelling, the color's
	/// hex, stored as the color it means.
	#[beet_core::test]
	async fn reads_a_typed_field_by_its_spelling() {
		let (mut world, root) = serve("RequestProps", false).await;
		text(&mut world, root, Request::get("card?accent=%23ff8800"))
			.await
			.xpect_contains("<h2>Hi</h2>")
			.xnot()
			.xpect_contains("<pre>");
		refusal(&mut world, root, Request::get("card?accent=nope"))
			.await
			.xpect_contains("`--accent` (occurrence 1, `--accent=nope`)");
		let schemas = world.resource::<SchemaRegistry>().clone();
		let types = world.resource::<AppTypeRegistry>().clone();
		let types = types.read();
		let mut props = RequestProps::default();
		props.set_request(Some(PropsRequest {
			params: RequestParams::parse_query("accent=%23ff8800"),
			..default()
		}));
		props
			.resolve(
				SchemaResolver::new(&schemas, &types),
				&ValueSchema::Struct(StructSchema {
					fields: vec![NamedFieldSchema::new(
						"accent",
						ValueSchema::reference(ValueSchema::COLOR),
					)],
					..default()
				}),
				None,
			)
			.unwrap()
			.unwrap()
			.get("accent")
			.unwrap()
			.clone()
			.into_serde::<bevy::color::Color>()
			.unwrap()
			.xpect_eq(bevy::color::Color::Srgba(
				bevy::color::Srgba::hex("#ff8800").unwrap(),
			));
	}

	/// A document whose props are a scalar reads them as the one param its
	/// `key` names, with no hidden wrapping of its schema.
	#[beet_core::test]
	async fn a_scalar_root_reads_its_key() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, &[
			("Count.bsx", r#"<U32Field default={1}/><b>{@prop}</b>"#),
			(
				"main.bsx",
				r#"<Router><Route path="count" {PrefabPage}><template><Instance document="./Count" props={2} {RequestProps{key:"count"}}/></template></Route></Router>"#,
			),
		])
		.await;
		text(&mut world, root, Request::get("count"))
			.await
			.xpect_contains("<b>2</b>");
		text(&mut world, root, Request::get("count?count=4"))
			.await
			.xpect_contains("<b>4</b>");
	}

	/// One route's inputs read alike everywhere: its `--help`, the
	/// projection an agent tool describes, and the controls a route form
	/// generates.
	#[beet_core::test]
	async fn one_route_reads_alike_everywhere() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, &[
			("Card.bsx", CARD),
			(
				"main.bsx",
				r#"<Router {HelpHandler}><Route path="card" {PrefabPage}><template><Instance document="./Card" props={{title:"Hi", mode:"light"}} {RequestProps{pin:["mode"]}}/></template></Route><Route path="form" {ScenePage{document:"form.bsx"}}/></Router>"#,
			),
			("form.bsx", r#"<RouteForm route="card"/>"#),
		])
		.await;
		world.entity(root).get::<TemplateError>().xpect_none();
		let node = RouteTree::of(&world, root)
			.unwrap()
			.by_prefix("card")
			.unwrap()
			.clone();
		let keys = RouteInputs::new(
			&node.params,
			&node.path,
			"card",
			RequestParams::new(),
		)
		.schema()
		.fields
		.into_iter()
		.map(|field| field.key)
		.collect::<Vec<_>>();
		node.params
			.own()
			.map(|param| SmolStr::from(param.key()))
			.collect::<Vec<_>>()
			.xpect_eq(keys.clone());
		for input in ["title", "count", "accent"] {
			keys.contains(&SmolStr::from(input)).xpect_true();
		}
		keys.contains(&SmolStr::from("mode")).xpect_false();
		let help =
			text(&mut world, root, Request::from_cli_str("card --help")).await;
		let form = text(&mut world, root, Request::get("form")).await;
		for key in &keys {
			help.as_str().xpect_contains(format!(
				"<td>{}</td>",
				field_name_ext::flag(key)
			));
			form.as_str().xpect_contains(format!("name=\"{key}\""));
		}
	}
}
