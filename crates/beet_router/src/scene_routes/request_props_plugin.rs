//! What a [`RequestProps`] needs of the router, see [`RequestPropsPlugin`].
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Wires [`RequestProps`] into the router.
///
/// - **The request**: an instance built for a request, ie a [`PrefabPage`]'s
///   template cloned for one or a [`ScenePage`] document activated for one,
///   captures it as it is built, so its activation resolves the request over
///   its inline props.
/// - **A page's declarations**: a [`ScenePage`] route declares what its
///   document reads, folded at compile into the package record's
///   [`RequestInputs`], so no page is fetched to list them.
/// - **A template's declarations**: the held original of an instance in a
///   template, an [`Instance`] its route's steps hold, declares its own
///   adapter's inputs, its document's schema read once its scene is held,
///   and whatever that document reads as it renders, off the record.
///
/// - **Record params' declarations**: a [`RecordParams`] owns the params its
///   record is written back into, folded into a page's [`RequestInputs`] at
///   compile beside its request instances, and declared by a held one in a
///   template as it lands.
///
/// Each lands as [`RouteParams`] on the entity it describes, a route or a
/// step of one, so `--help`, a strict url space, a route form and an agent
/// tool see them, declared again when the package is linked again.
#[derive(Default)]
pub struct RequestPropsPlugin;

impl Plugin for RequestPropsPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<RequestProps>()
			.register_type::<RequestInstances>()
			.register_type::<RecordParamsSites>()
			.register_type::<RequestInputs>()
			.add_observer(capture_request)
			.add_observer(declare_adapter)
			.add_observer(declare_instance)
			.add_observer(declare_record_params)
			.add_observer(declare_page)
			.add_observer(declare_again);
	}
}

/// Observer: capture the request the instance is built for, in place, so its
/// activation, queued behind this insert, reads it. An instance built for
/// none captures none.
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

/// Observer: an adapter landing on a held instance declares it again.
fn declare_adapter(
	ev: On<Insert<RequestProps>>,
	build_root: Option<Res<TemplateBuildRoot>>,
	commands: Commands,
) {
	RequestPropsPlugin::queue_instance(ev.entity, build_root, commands);
}

/// Observer: a held instance declares what it reads, which
/// [`declare_held`](RequestPropsPlugin::declare_held) tells once it has
/// landed.
fn declare_instance(
	ev: On<Insert<Instance>>,
	build_root: Option<Res<TemplateBuildRoot>>,
	commands: Commands,
) {
	RequestPropsPlugin::queue_instance(ev.entity, build_root, commands);
}

/// Observer: a held `RecordParams` declares the params it owns, once every
/// component beside it has landed.
fn declare_record_params(
	ev: On<Insert<RecordParams>>,
	build_root: Option<Res<TemplateBuildRoot>>,
	mut commands: Commands,
) {
	let entity = ev.entity;
	let root = build_root.map(|root| **root).unwrap_or(entity);
	commands.queue(move |world: &mut World| {
		RequestPropsPlugin::declare_record_params(world, entity, root)
	});
}

/// Observer: a page route declares what its document reads.
fn declare_page(ev: On<Insert<ScenePage>>, mut commands: Commands) {
	let route = ev.entity;
	commands.queue(move |world: &mut World| {
		RequestPropsPlugin::declare_page(world, route)
	});
}

/// Observer: a package linked again, ie recompiled by a content reload,
/// declares every page and held instance beneath it again, since what a document
/// reads may have changed with any document it renders.
fn declare_again(
	ev: On<Insert<LinkedPackage>>,
	children: Query<&Children, Allow<Held>>,
	pages: Query<(), With<ScenePage>>,
	held: Query<(), (With<Instance>, With<Held>, Allow<Held>)>,
	record_params_query: Query<
		(),
		(With<RecordParams>, With<Held>, Allow<Held>),
	>,
	mut commands: Commands,
) {
	for entity in children.iter_descendants(ev.entity) {
		if record_params_query.contains(entity) {
			commands.queue(move |world: &mut World| {
				RequestPropsPlugin::declare_record_params(world, entity, entity)
			});
		}
		if pages.contains(entity) {
			commands.queue(move |world: &mut World| {
				// a page whose file is gone goes with it once its folder is
				// read again, and one written by hand says so when asked for
				if RequestPropsPlugin::is_held(world, entity) {
					RequestPropsPlugin::declare_page(world, entity)
				}
			});
		} else if held.contains(entity) {
			commands.queue(move |world: &mut World| {
				RequestPropsPlugin::declare_held(world, entity, entity)
			});
		}
	}
}

impl RequestPropsPlugin {
	/// Queue [`declare_held`](Self::declare_held) for `entity`, parking on the
	/// root being built, read now since it is gone by then.
	fn queue_instance(
		entity: Entity,
		build_root: Option<Res<TemplateBuildRoot>>,
		mut commands: Commands,
	) {
		let root = build_root.map(|root| **root).unwrap_or(entity);
		commands.queue(move |world: &mut World| {
			Self::declare_held(world, entity, root)
		});
	}

	/// Whether the package above the [`ScenePage`] route `route` holds its
	/// document.
	fn is_held(world: &mut World, route: Entity) -> bool {
		let Some(document) = world
			.get::<ScenePage>(route)
			.map(|page| page.document.clone())
		else {
			return false;
		};
		world.with_state::<LinkedPackageQuery, _>(|packages| {
			packages.get(route).is_ok_and(|linked| {
				!linked.package().files().completions(&document).is_empty()
			})
		})
	}

	/// Declare on the [`ScenePage`] route `route` what its document reads,
	/// off the record of the package linked above it, or nothing where it
	/// reads nothing.
	fn declare_page(world: &mut World, route: Entity) {
		let Some(document) = world
			.get::<ScenePage>(route)
			.map(|page| DocPath::from(page.document.clone()))
		else {
			return;
		};
		// a page with no package linked above it serves nothing to declare
		let Ok(linked) =
			world.with_state::<LinkedPackageQuery, _>(|packages| {
				packages.get(route)
			})
		else {
			return;
		};
		let declared = Self::recorded(&linked, &document).and_then(|inputs| {
			inputs
				.filter(|inputs| !inputs.is_empty())
				.map(|inputs| {
					let types = world.resource::<AppTypeRegistry>().read();
					inputs.declaration(Some(&types))
				})
				.transpose()
		});
		match declared {
			Ok(declaration) => Self::set(world, route, declaration),
			Err(err) => Self::fail(
				world,
				route,
				bevyhow!("<ScenePage document=\"{document}\">: {err}"),
			),
		}
	}

	/// Declare what the instance at `entity` reads where it is held, at once when
	/// its adapter needs no schema or its document's scene is held, else
	/// once that has loaded, `root` the build its load parks on and a
	/// refusal is recorded on.
	fn declare_held(world: &mut World, entity: Entity, root: Entity) {
		let Some((held, unheld)) = Self::holding(world, entity) else {
			return;
		};
		if !held {
			return;
		}
		let Ok(entity_ref) = world.get_entity(entity) else {
			return;
		};
		let adapter = entity_ref.get::<RequestProps>().cloned();
		let Some(instance) = entity_ref.get::<Instance>().cloned() else {
			if adapter.is_some() {
				Self::fail(
					world,
					root,
					bevyhow!(
						"`RequestProps` reads a document's fields, so it is spread on an `<Instance>`"
					),
				);
			}
			return;
		};
		let document = instance.document.clone();
		let label =
			format!("<Instance document=\"{document}\" {{RequestProps}}>");
		// a held entity is outside every query, so its package is the
		// nearest one above the template
		let linked =
			match world.with_state::<LinkedPackageQuery, _>(|packages| {
				packages.get(unheld)
			}) {
				Ok(linked) => linked,
				// a plain instance in a tree linking no package reads nothing
				Err(_) if adapter.is_none() => return,
				Err(err) => {
					return Self::fail(world, root, bevyhow!("{label}: {err}"));
				}
			};
		let rendered = match Self::recorded(&linked, &document) {
			Ok(rendered) => rendered.unwrap_or_default(),
			Err(_) if adapter.is_none() => return,
			Err(err) => {
				return Self::fail(world, root, bevyhow!("{label}: {err}"));
			}
		};
		let Some(adapter) = adapter else {
			let declaration = match rendered.is_empty() {
				true => Ok(None),
				false => {
					let types = world.resource::<AppTypeRegistry>().read();
					rendered.declaration(Some(&types)).map(Some)
				}
			};
			return match declaration {
				Ok(declaration) => Self::set(world, entity, declaration),
				Err(err) => Self::fail(world, root, bevyhow!("{label}: {err}")),
			};
		};
		match linked.held(world, &document) {
			Ok(Some(prefab)) => {
				Self::push(world, entity, root, &prefab, &adapter, rendered)
			}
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
									Ok(prefab) => Self::push(
										world, id, root, &prefab, &adapter,
										rendered,
									),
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

	/// Declare on the held `RecordParams` at `entity` the params it owns: of its
	/// collection's fields, declared by the package above the template, or
	/// its inline record's authored shape, failing `root` for a record with
	/// neither. A record of a collection another package defined declares
	/// nothing, its params read leniently.
	fn declare_record_params(world: &mut World, entity: Entity, root: Entity) {
		let Some((true, unheld)) = Self::holding(world, entity) else {
			return;
		};
		let Ok(entity_ref) = world.get_entity(entity) else {
			return;
		};
		let Some(adapter) = entity_ref.get::<RecordParams>().cloned() else {
			return;
		};
		let (schema, base) = match entity_ref.get::<Record>().cloned() {
			Some(Record {
				id: Some(RecordId::Named { collection, .. }),
				..
			}) => {
				let fields =
					world.with_state::<LinkedPackageQuery, _>(|packages| {
						packages.get(unheld).ok().and_then(|linked| {
							linked
								.package()
								.body()
								.try_get::<Collections>()
								.ok()
								.flatten()?
								.get(&collection)?
								.fields
								.clone()
						})
					});
				let Some(fields) = fields else {
					return;
				};
				let base = fields.default_value();
				(fields, Some(base))
			}
			Some(record) if !record.value.is_null() => {
				(ValueSchema::shaped_by(&record.value), Some(record.value))
			}
			_ => {
				return Self::fail(
					world,
					root,
					bevyhow!("{}", RecordParams::UNSHAPED),
				);
			}
		};
		let types = world.resource::<AppTypeRegistry>().clone();
		let types = types.read();
		let declared = adapter
			.declared(
				SchemaResolver::default().with_types(&types),
				&schema,
				base.as_ref(),
			)
			.and_then(|inputs| inputs.contract(Some(&types)))
			.map(|contract| {
				ParamsDeclaration::of_contract(RecordParams::NAME, contract)
			});
		drop(types);
		match declared {
			Ok(declaration) => {
				if let Ok(mut entity) = world.get_entity_mut(entity) {
					ParamsScope::Route.push(&mut entity, declaration);
				}
			}
			Err(err) => {
				Self::fail(world, root, bevyhow!("{{RecordParams}}: {err}"))
			}
		}
	}

	/// What the document `document` names reads as it renders, off the
	/// record of the package owning it, `None` where it reads nothing.
	fn recorded(
		linked: &LinkedPackage,
		document: &DocPath,
	) -> Result<Option<DocumentInputs>> {
		let (owner, local) = linked.locate(document)?;
		let (path, _) = owner.package().scene(&local)?;
		RequestInputs::read(owner.package().body(), &path)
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

	/// Declare on the instance at `entity` what `adapter` reads of `prefab`'s
	/// schema and what that document reads as it `rendered`, a refusal
	/// recorded on `root`.
	fn push(
		world: &mut World,
		entity: Entity,
		root: Entity,
		prefab: &InstancePrefab,
		adapter: &RequestProps,
		rendered: DocumentInputs,
	) {
		let Some(instance) = world.get::<Instance>(entity).cloned() else {
			return;
		};
		let label = format!(
			"<Instance document=\"{}\" {{RequestProps}}>",
			instance.document
		);
		let Some(schema) = prefab.schema() else {
			return Self::fail(
				world,
				root,
				bevyhow!(
					"{label}: {} declares no field, so `RequestProps` has nothing to read",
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
		let resolver = SchemaResolver::new(&schemas, &types)
			.with_package(prefab.package());
		let declared = adapter
			.inputs(resolver, &schema.schema, instance.props.as_ref())
			.and_then(|own| own.with(rendered))
			.and_then(|inputs| inputs.declaration(Some(&types)));
		drop(types);
		match declared {
			Ok(declaration) => Self::set(world, entity, Some(declaration)),
			Err(err) => Self::fail(world, root, bevyhow!("{label}: {err}")),
		}
	}

	/// Set the [`RequestProps`] declaration on `entity`, or retract an
	/// earlier one where it reads nothing.
	fn set(
		world: &mut World,
		entity: Entity,
		declaration: Option<ParamsDeclaration>,
	) {
		let Ok(mut entity) = world.get_entity_mut(entity) else {
			return;
		};
		match declaration {
			Some(declaration) => {
				ParamsScope::Route.push(&mut entity, declaration)
			}
			None => ParamsScope::Route.retract(&mut entity, RequestProps::NAME),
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
	use beet_scene::prelude::*;

	/// A card taking a title, a mode and a count.
	const CARD: &str = r##"<StringField name="title" description="The heading"/><StringField name="mode" default="auto"/><U32Field name="count" default=1/><SchemaField name="accent" schema="org.beet.core#color" default="#000000"/><h2>{$prop:title}</h2><i>{$prop:mode}</i><b>{$prop:count}</b>"##;

	/// A runtime serving `card`, the card instanced per request under
	/// `adapter`, its router `strict` where asked.
	async fn serve(adapter: &str, strict: bool) -> (World, Entity) {
		let strict = match strict {
			true => " {RejectUnknownParams}",
			false => "",
		};
		load(&format!(
			r#"<Router {{HelpHandler}}{strict}><Route path="card" {{PrefabPage}}><template><Instance document="./Card" props={{title:"Hi", mode:"light"}} {{{adapter}}}/></template></Route></Router>"#
		))
		.await
	}

	/// A runtime whose one route, `mount` over [`PrefabPage`], instances the
	/// card per request.
	async fn serve_at(mount: &str) -> (World, Entity) {
		load(&format!(
			r#"<Router><Route path="{mount}" {{PrefabPage}}><template><Instance document="./Card" props={{title:"Hi"}} {{RequestProps}}/></template></Route></Router>"#
		))
		.await
	}

	/// A runtime of `main` beside the card, what its build raised recorded.
	async fn load(main: &str) -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		RaisedErrors::record(&mut world);
		let root = test_package::load_files(&mut world, &[
			("Card.bsx", CARD),
			("main.bsx", main),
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

	/// `url` typed on a command line, so a strict url space takes the params
	/// its route declares alone.
	fn typed(url: impl Into<Url>) -> Request {
		Request::get(url).xtap(TypedAddress::insert)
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

	/// A capture the scene names is the document's input of that name, read as
	/// the input's own type and no longer a flag.
	#[beet_core::test]
	async fn a_capture_supplies_an_input() {
		let (mut world, root) = serve_at("card/:title/:count?").await;
		text(&mut world, root, Request::get("card/Yo/4"))
			.await
			.xpect_contains("<h2>Yo</h2>")
			.xpect_contains("<b>4</b>");
		text(&mut world, root, Request::get("card/Yo?mode=dark"))
			.await
			.xpect_contains("<i>dark</i>")
			.xpect_contains("<b>1</b>");
		refusal(&mut world, root, Request::get("card/Yo?title=Hey"))
			.await
			.xpect_contains("`--title` is positional");
		refusal(&mut world, root, Request::get("card/Yo/many"))
			.await
			.xpect_contains("count");
	}

	/// A capture its input could never read is refused as the route builds.
	#[beet_core::test]
	async fn a_capture_an_input_cannot_read_is_refused() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		test_package::load_failure(&mut world, &[
			("Card.bsx", CARD),
			(
				"main.bsx",
				r#"<Router><Route path="card/*count" {PrefabPage}><template><Instance document="./Card" {RequestProps}/></template></Route></Router>"#,
			),
		])
		.await
			.xpect_contains(
				"`*count` from the path `card/*count` of `<Route>` at main.bsx:1:9",
			)
			.xpect_contains("supplies an input of `RequestProps`");
	}

	#[beet_core::test]
	async fn help_lists_the_inputs() {
		let (mut world, root) =
			serve(r#"RequestProps{pin:["mode"]}"#, false).await;
		text(&mut world, root, Request::from_cli_str("card --help"))
			.await
			.xpect_contains("<td>title</td><td>string</td><td>no</td>")
			.xpect_contains("<td>The heading</td>")
			.xpect_contains("<td>count</td>")
			.xnot()
			.xpect_contains("<td>mode</td>");
	}

	#[beet_core::test]
	async fn refuses_a_pinned_field() {
		let (mut world, root) =
			serve(r#"RequestProps{pin:["mode"]}"#, true).await;
		refusal(&mut world, root, typed("card?mode=dark"))
			.await
			.xpect_contains("`--mode` is pinned");
		// a strict url space knows the inputs and refuses the rest
		refusal(&mut world, root, typed("card?titel=x"))
			.await
			.xpect_contains("did you mean `--title`?");
		text(&mut world, root, typed("card?title=x"))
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
			("Count.bsx", r#"<U32Field default=1/><b>{$prop}</b>"#),
			(
				"main.bsx",
				r#"<Router><Route path="count" {PrefabPage}><template><Instance document="./Count" props=2 {RequestProps{key:"count"}}/></template></Route></Router>"#,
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
				r#"<Router {HelpHandler}><Route path="card" {PrefabPage}><template><Instance document="./Card" props={title:"Hi", mode:"light"} {RequestProps{pin:["mode"]}}/></template></Route><Route path="form" {ScenePage{document:"form.bsx"}}/></Router>"#,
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
		let fields = RouteInputs::new(
			&node.params,
			&node.path,
			"card",
			RequestParams::new(),
		)
		.schema()
		.fields;
		let keys = fields
			.iter()
			.map(|field| field.key.clone())
			.collect::<Vec<_>>();
		node.params
			.own_flags()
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
		for field in &fields {
			help.as_str().xpect_contains(format!(
				"<td>{}</td>",
				field_name_ext::flag(&field.key)
			));
			// a value is one named control, a list its rows under a legend
			match field.schema.through_optional() {
				ValueSchema::List(_) => form.as_str().xpect_contains(format!(
					">{}</legend>",
					field_name_ext::humanize(&field.key)
				)),
				_ => form
					.as_str()
					.xpect_contains(format!("name=\"{}\"", field.key)),
			};
		}
	}

	/// A strict runtime of `files` beside `main`'s router.
	async fn strict(files: &[(&str, &str)]) -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, files).await;
		(world, root)
	}

	/// The router of a strict url space serving `routes`.
	fn router(routes: &str) -> String {
		format!(
			r#"<Router {{HelpHandler}} {{RejectUnknownParams}}>{routes}</Router>"#
		)
	}

	/// A page document's request instances are declared off the record, so a strict url
	/// space serving it accepts its inputs and refuses the rest.
	#[beet_core::test]
	async fn a_page_declares_its_inputs() {
		let main =
			router(r#"<Route path="card" {ScenePage{document:"card.bsx"}}/>"#);
		let (mut world, root) = strict(&[
			("Card.bsx", CARD),
			(
				"card.bsx",
				r#"<Instance document="./Card" props={title:"Hi", mode:"light"} {RequestProps{pin:["mode"]}}/>"#,
			),
			("main.bsx", &main),
		])
		.await;
		text(&mut world, root, typed("card?title=Yo&count=4"))
			.await
			.xpect_contains("<h2>Yo</h2>")
			.xpect_contains("<i>light</i>")
			.xpect_contains("<b>4</b>");
		text(&mut world, root, Request::from_cli_str("card --help"))
			.await
			.xpect_contains("<td>title</td><td>string</td><td>no</td>")
			.xpect_contains("<td>The heading</td>")
			.xnot()
			.xpect_contains("<td>mode</td>");
		refusal(&mut world, root, typed("card?titel=x"))
			.await
			.xpect_contains("did you mean `--title`?");
		refusal(&mut world, root, typed("card?mode=dark"))
			.await
			.xpect_contains("`--mode` is pinned");
	}

	/// A list naming its open row in the url declares that param and the row's
	/// fields, so a strict url space takes a link to a row, its edit with it.
	#[beet_core::test]
	async fn a_list_declares_its_open_row() {
		let main = router(
			r#"<Route path="swatches" {ScenePage{document:"swatches.bsx"}}/>"#,
		);
		let (mut world, root) = strict(&[
			("Swatch.bsx", r#"<StringField name="hue" default="red"/>"#),
			(
				"swatch/red.json",
				r#"{"schema":{"Ref":{"Document":"Swatch.bsx"}},"value":{"hue":"red"}}"#,
			),
			(
				"swatches.bsx",
				r#"<ul {RecordRows{folder:"swatch", fields:"Swatch.bsx", select:"swatch"}}><template><li>a row</li></template></ul>"#,
			),
			("main.bsx", &main),
		])
		.await;
		text(&mut world, root, Request::from_cli_str("swatches --help"))
			.await
			.xpect_contains("<td>swatch</td>")
			.xpect_contains("<td>hue</td>");
		text(&mut world, root, typed("swatches?swatch=red&hue=blue"))
			.await
			.xpect_contains("a row");
		refusal(&mut world, root, typed("swatches?swach=red"))
			.await
			.xpect_contains("did you mean `--swatch`?");
	}

	/// A row the url opens that does not read costs itself alone: its page is
	/// answered with the list.
	#[beet_core::test]
	async fn an_unreadable_row_answers_its_page() {
		let main = router(
			r#"<Route path="swatches" {ScenePage{document:"swatches.bsx"}}/>"#,
		);
		let (mut world, root) = strict(&[
			("Swatch.bsx", r#"<StringField name="hue" default="red"/>"#),
			("swatch/red.bsx", "<p>no value</p>"),
			(
				"swatches.bsx",
				r#"<ul {RecordRows{folder:"swatch", fields:"Swatch.bsx", select:"swatch"}}><template><li>a row</li></template></ul>"#,
			),
			("main.bsx", &main),
		])
		.await;
		text(&mut world, root, typed("swatches?swatch=red"))
			.await
			.xpect_contains("a row");
	}

	/// An instance in a document another renders is that document's input too,
	/// wherever it is served: a page, or a template holding it.
	#[beet_core::test]
	async fn a_rendered_instance_declares_through_its_document() {
		let main = router(
			r#"<Route path="page" {ScenePage{document:"page.bsx"}}/><Route path="held" {PrefabPage}><template><Instance document="./Layout"/></template></Route>"#,
		);
		let (mut world, root) = strict(&[
			("Card.bsx", CARD),
			(
				"Layout.bsx",
				r#"<main><Instance document="./Card" props={title:"Hi"} {RequestProps}/></main>"#,
			),
			("page.bsx", r#"<Instance document="./Layout"/>"#),
			("main.bsx", &main),
		])
		.await;
		for route in ["page", "held"] {
			text(&mut world, root, typed(format!("{route}?title=Yo")))
				.await
				.xpect_contains("<h2>Yo</h2>");
			text(
				&mut world,
				root,
				Request::from_cli_str(&format!("{route} --help")),
			)
			.await
			.xpect_contains("<td>count</td>");
		}
	}

	/// The record holds what each document reads as it renders: not the
	/// document instanced, nor an instance in a template, which renders apart.
	#[beet_core::test]
	async fn the_record_holds_what_each_document_reads() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let (_store, linked) = test_package::link_files(&mut world, &[
			("Card.bsx", CARD),
			(
				"card.bsx",
				r#"<Instance document="./Card" props={title:"Hi", mode:"light"} {RequestProps{pin:["mode"]}}/>"#,
			),
			("page.bsx", r#"<section><Instance document="./card"/></section>"#),
			(
				"rows.bsx",
				r#"<template><Instance document="./Card" props={title:"Hi"} {RequestProps}/></template>"#,
			),
			("main.bsx", "<Router/>"),
		])
		.await;
		let inputs = linked.package().body().get::<RequestInputs>().unwrap();
		inputs
			.0
			.keys()
			.map(FwdPath::to_string)
			.collect::<Vec<_>>()
			.xpect_eq(vec!["card.bsx".to_string(), "page.bsx".to_string()]);
		let card = inputs.get(&fwd_path!("card.bsx")).unwrap();
		card.fields
			.iter()
			.map(|field| field.key.as_str())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["title", "count", "accent"]);
		card.pins[0].path.xpect_eq(vec![SmolStr::from("mode")]);
		inputs
			.get(&fwd_path!("page.bsx"))
			.unwrap()
			.xpect_eq(card.clone());
	}

	/// The compile of `files`' refusal.
	async fn refused(files: &[(&str, &str)]) -> String {
		let world = (AsyncPlugin, RouterPlugin).into_world();
		let store = test_package::store(files).await;
		PackageCompiler::new(
			DocParsers::of(&world).clone(),
			PackageLoader::local_pds(&store),
		)
		.compile(&store, &fwd_path!("main.bsx"))
		.await
		.unwrap_err()
		.to_string()
	}

	/// Two instances one document renders reading one param apart, or one
	/// pinning what the other takes, refuse the compile.
	#[beet_core::test]
	async fn refuses_two_instances_reading_one_param_apart() {
		refused(&[
			("Card.bsx", CARD),
			("Count.bsx", r#"<U32Field name="title"/><b>{$prop:title}</b>"#),
			(
				"page.bsx",
				r#"<Instance document="./Card" props={title:"Hi"} {RequestProps}/><Instance document="./Count" props={title:2} {RequestProps}/>"#,
			),
			("main.bsx", "<Router/>"),
		])
		.await
		.xpect_contains("page.bsx at `")
		.xpect_contains("two instances read `--title`");
		refused(&[
			("Card.bsx", CARD),
			(
				"page.bsx",
				r#"<Instance document="./Card" props={title:"Hi", mode:"light"} {RequestProps{pin:["mode"]}}/><Instance document="./Card" props={title:"Hi"} {RequestProps{only:["mode"]}}/>"#,
			),
			("main.bsx", "<Router/>"),
		])
		.await
		.xpect_contains("`--mode` is pinned by one instance and read by another");
	}

	/// A dependency's document reads what its own record says, so a page
	/// rendering it declares the inputs of an instance only the dependency
	/// holds.
	#[beet_core::test]
	async fn a_dependency_declares_through_its_record() {
		let main = format!(
			r#"<Package name="app" version="0.1.0"><Dependency path="kit"/></Package>{}"#,
			router(r#"<Route path="page" {ScenePage{document:"page.bsx"}}/>"#)
		);
		let (mut world, _) = strict(&[
			(
				"kit/main.bsx",
				r#"<Package name="widgets" version="0.1.0"><Export name="Banner.bsx" path="Banner.bsx"/></Package>"#,
			),
			("kit/Card.bsx", CARD),
			(
				"kit/Banner.bsx",
				r#"<Instance document="./Card" props={title:"Hi"} {RequestProps{only:["title"]}}/>"#,
			),
			("page.bsx", r#"<Instance document="kit/Banner.bsx"/>"#),
			("main.bsx", &main),
		])
		.await;
		let root = world
			.query_filtered::<Entity, With<Router>>()
			.single(&world)
			.unwrap();
		text(&mut world, root, typed("page?title=Yo"))
			.await
			.xpect_contains("<h2>Yo</h2>");
		refusal(&mut world, root, typed("page?count=2"))
			.await
			.xpect_contains("`--count`");
	}

	/// A counter bound to the url, its record's authored value its shape.
	const COUNTER: &str = r#"<p {Record{value:{count:0, label:"beets"}}} {RecordParams{pin:["label"]}}>{$record:count} {$record:label}</p>"#;

	/// A `RecordParams` owns its params, declared by a page off the record and by
	/// a template as it lands, so a strict url space reads them and the
	/// first paint shows them.
	#[beet_core::test]
	async fn declares_a_records_params() {
		let main = router(&format!(
			r#"<Route path="page" {{ScenePage{{document:"page.bsx"}}}}/><Route path="held" {{PrefabPage}}><template>{COUNTER}</template></Route>"#
		));
		let (mut world, root) =
			strict(&[("page.bsx", COUNTER), ("main.bsx", &main)]).await;
		for route in ["page", "held"] {
			text(&mut world, root, typed(format!("{route}?count=4")))
				.await
				.xpect_contains("4 beets");
			text(
				&mut world,
				root,
				Request::from_cli_str(&format!("{route} --help")),
			)
			.await
			.xpect_contains("<td>count</td>")
			.xnot()
			.xpect_contains("<td>label</td>");
			refusal(&mut world, root, typed(format!("{route}?cuont=4")))
				.await
				.xpect_contains("did you mean `--count`?");
		}
	}

	/// A param a `RecordParams` owns read by anything else refuses the compile,
	/// since the `RecordParams` writes it back as its record is edited.
	#[beet_core::test]
	async fn refuses_an_owned_param_read_elsewhere() {
		refused(&[
			("Card.bsx", CARD),
			(
				"page.bsx",
				r#"<main><p {Record{value:{title:"x"}}} {RecordParams}>{$record:title}</p><Instance document="./Card" props={title:"Hi"} {RequestProps}/></main>"#,
			),
			("main.bsx", "<Router/>"),
		])
		.await
		.xpect_contains("`--title` is owned by a `RecordParams`");
		refused(&[
			(
				"page.bsx",
				r#"<main><p {Record{value:{title:"x"}}} {RecordParams}>{$record:title}</p><b {Record{value:{title:"y"}}} {RecordParams}>{$record:title}</b></main>"#,
			),
			("main.bsx", "<Router/>"),
		])
		.await
		.xpect_contains("`--title` is owned by a `RecordParams`");
	}

	/// A `RecordParams` whose record has no shape, only its bindings' default
	/// values, fails its document, since it would own no declared params.
	#[beet_core::test]
	async fn refuses_an_unshaped_record() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let (_store, linked) = test_package::link_files(&mut world, &[
			("page.bsx", "<p {RecordParams}>{$record:count=0}</p>"),
			("main.bsx", "<Router/>"),
		])
		.await;
		linked
			.package()
			.body()
			.get::<CompileWarnings>()
			.unwrap()
			.failed_document(&fwd_path!("page.bsx"))
			.unwrap()
			.0
			.as_str()
			.xpect_contains("which has no shape");
	}

	/// A reload declares every page again as one batch, so its router
	/// rebuilds its url space once where what they read moved, rather than
	/// once a page, and not at all where none did.
	#[beet_core::test]
	async fn a_reload_rebuilds_once() {
		let mut world =
			(MinimalPlugins, AsyncPlugin, RouterPlugin).into_world();
		let mut files = (0..10)
			.map(|index| {
				(
					format!("page-{index}.bsx"),
					r#"<Instance document="./Card" props={title:"Hi"} {RequestProps}/>"#
						.to_string(),
				)
			})
			.collect::<Vec<_>>();
		let routes = (0..10)
			.map(|index| {
				format!(
					r#"<Route path="page-{index}" {{ScenePage{{document:"page-{index}.bsx"}}}}/>"#
				)
			})
			.collect::<String>();
		files.push(("main.bsx".into(), format!("<Router>{routes}</Router>")));
		files.push(("Card.bsx".into(), CARD.into()));
		let files = files
			.iter()
			.map(|(path, body)| (path.as_str(), body.as_str()))
			.collect::<Vec<_>>();
		let store = test_package::store(&files).await;
		let root = test_package::load(&mut world, &store).await;

		for (card, rebuilds) in [
			(format!("{CARD}<p>more</p>"), 0),
			(format!(r#"<StringField name="kicker"/>{CARD}"#), 1),
		] {
			store.insert(&fwd_path!("Card.bsx"), card).await.unwrap();
			RouteTree::count_rebuilds(&mut world);
			world
				.run_async_local_then(async move |world| {
					LinkedPackage::reload(&world, root, true).await
				})
				.await
				.unwrap();
			world.flush();
			RouteTree::rebuilds(&world).xpect_eq(rebuilds);
		}
	}

	/// Someone living on a street.
	#[derive(Debug, Default, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Neighbor {
		name: SmolStr,
		street: SmolStr,
	}

	/// Knows another neighbor.
	#[derive(Debug, Component, Reflect)]
	#[reflect(Component, Relationship)]
	#[relationship(relationship_target = KnownBy)]
	struct Knows(Entity);

	/// What is known of a link.
	#[derive(Debug, Default, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Tie {
		kind: SmolStr,
		status: SmolStr,
		source: SmolStr,
	}

	#[derive(Debug, Component)]
	#[relationship_target(relationship = Knows)]
	struct KnownBy(Vec<Entity>);

	/// A network draws what its router holds for the page a request asks for,
	/// each of its links another request that page answers: a node selected, a
	/// group opened and both kept as the next is chosen.
	#[beet_core::test]
	async fn a_network_is_opened_by_its_address() {
		use beet_vector::prelude::*;
		let mut world =
			(AsyncPlugin, RouterPlugin, VectorPlugin, |app: &mut App| {
				app.register_type::<Neighbor>()
					.register_type::<Knows>()
					.register_type::<Tie>();
			})
				.into_world();
		let root = test_package::load_files(&mut world, &[
			(
				"Neighbors.bsx",
				r#"<SchemaField name="view" schema="org.beet.vector#networkState"/>
				<NetworkView title="Who knows whom" view=$prop:view
					nodes=["Neighbor"] links=["Knows"]
					label="Neighbor.name" group=["Neighbor.street"]
					kind="Tie.kind" certainty="Tie.status" certain=["seen", "said by one"]
					detail=["Tie.source"] limit=2/>"#,
			),
			(
				"main.bsx",
				r#"<Router {RejectUnknownParams}>
				<Route path="neighbors" {PrefabPage}><template><Instance document="Neighbors.bsx" {RequestProps}/></template></Route>
				<Neighbor name="Ada" street="Hill" {Knows($entity:bo)}>
					<Entity {(Knows($entity:cy), Tie{kind: "lent to", status: "said by one", source: "https://example.com/minutes"})}/>
				</Neighbor>
				<Neighbor bx:ref="bo" name="Bo" street="Hill"/>
				<Neighbor bx:ref="cy" name="Cy" street="Quay"/>
				</Router>"#,
			),
		])
		.await;
		let page = text(&mut world, root, typed("neighbors")).await;
		page.as_str().xpect_contains("3 nodes and 2 links.");
		// follows the first link of `html` holding `param`
		let follow = |html: &str, param: &str| {
			html.split("href=\"")
				.skip(1)
				.filter_map(|rest| rest.split('"').next())
				.find(|href| href.contains(param))
				.unwrap_or_else(|| panic!("no link holds `{param}`: {html}"))
				.replace("&amp;", "&")
				.split('#')
				.next()
				.unwrap()
				.xmap(|query| format!("neighbors{query}"))
		};
		let opened = follow(&page, "view.open=");
		let page = text(&mut world, root, typed(&opened)).await;
		page.as_str().xpect_contains(", close</text>");
		let selected = follow(&page, "view.select=ada&");
		selected.as_str().xpect_contains("view.open=");
		text(&mut world, root, typed(&selected))
			.await
			.xpect_contains("<strong>Ada</strong>")
			.xpect_contains(", close</text>")
			.xpect_contains("lent to Cy, said by one");
		// a strict url space knows a view's fields and no others
		refusal(&mut world, root, typed("neighbors?view.selct=ada"))
			.await
			.xpect_contains("did you mean `select`?");
	}
}
