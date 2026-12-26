//! [`RouteForm`]: a form generated from a route's inputs, invoking the route
//! only when submitted.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// A form generated from the inputs of the route at `route`
/// ([`RouteInputs`]), the params its `--help` lists, invoking the route only
/// when submitted.
///
/// Its controls edit a draft of its own, so a control moved runs nothing: a
/// route with side effects runs once per submission, never per keystroke or
/// per slider step. A submission navigates the surface the form sits on to
/// the route, the draft written as its params as a link reads them, ie
/// `/act?count=4`, so the request is the one a link to it makes. An instance
/// whose props a control edits live is the other interaction, a
/// [`DynamicForm`] bound to its document.
///
/// ```bsx
/// <RouteForm route="deploy" params="stage=prod">
/// 	<button>"Deploy"</button>
/// </RouteForm>
/// ```
///
/// The draft holds what the request rendering the form gave the route, where
/// that is the route it submits to, and nothing else, so a field left alone
/// keeps reading the route's own base. Its default slot lands inside the
/// `<form>` after the controls, where the submit button goes.
///
/// ## Errors
///
/// Errors when built outside a route render, since it reads the
/// [`RequestContext`], ie in a [`PrefabPage`]'s `<template>`, which expands
/// once with its route, and when the url space rendering the form has no
/// route at `route`.
#[template(system)]
pub fn RouteForm(
	/// The route's path as a person types it, its static segments, ie
	/// `eval/build` for `eval/build/*rubric`: the route rendering the form
	/// where omitted.
	#[prop]
	route: Option<String>,
	/// The params sent with every submission, as a query string, which the
	/// form offers no control for.
	#[prop(default)]
	params: String,
	stack: Res<RequestContextStack>,
	trees: Query<&RouteTree>,
) -> Result<impl Bundle> {
	let cx = stack.try_current().ok_or_else(|| {
		bevyhow!(
			"`<RouteForm/>` reads the request rendering it, so it builds in a page built per request, ie a `ScenePage` document"
		)
	})?;
	let tree = trees.get(cx.router())?;
	let current = cx.current_path().to_string();
	let prefix = route.unwrap_or_else(|| current.clone());
	let node = tree.by_prefix(&prefix).ok_or_else(|| {
		bevyhow!(
			"`<RouteForm route=\"{prefix}\"/>` names no route of its url space"
		)
	})?;
	let inputs = RouteInputs::new(
		&node.params,
		&node.path,
		&prefix,
		RequestParams::parse_query(&params),
	);
	let draft = match node.entity == cx.route() {
		true => inputs.arguments_of(cx.parts().params()),
		false => Map::default(),
	};
	let schema = ValueSchema::Struct(inputs.schema());
	rsx! {
		<div {(Record::inline(Value::Map(draft)), RouteSubmission(inputs))}>
			<DynamicForm schema=schema>
				<slot/>
			</DynamicForm>
		</div>
	}
	.xok()
}

/// Where a [`RouteForm`]'s draft, the [`Record`] beside it, is submitted:
/// the route's inputs, which write it as the request.
#[derive(Debug, Clone, Component)]
pub struct RouteSubmission(pub RouteInputs);

/// Wires [`RouteForm`]: registered by name, and its submission navigating
/// the surface's [`Navigator`].
#[derive(Default)]
pub struct RouteFormPlugin;

impl Plugin for RouteFormPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<RouteForm>()
			.add_observer(RouteSubmission::submit);
	}
}

impl RouteSubmission {
	/// Observer: a submitted form inside a [`RouteForm`] navigates the
	/// navigator on its surface to the route its draft addresses. A form
	/// rendered once, with no surface to navigate, submits nothing.
	fn submit(
		ev: On<Submit>,
		parents: Query<&ChildOf>,
		submissions: Query<(&RouteSubmission, &Record)>,
		surfaces: SurfaceQuery,
		navigators: Query<(), With<Navigator>>,
		mut commands: Commands,
	) -> Result {
		let form = ev.form;
		let Some((submission, draft)) = parents
			.iter_ancestors_inclusive(form)
			.find_map(|ancestor| submissions.get(ancestor).ok())
		else {
			return Ok(());
		};
		let Some(navigator) = surfaces
			.surface_of(form)
			.filter(|surface| navigators.contains(*surface))
		else {
			return Ok(());
		};
		let arguments = match &draft.value {
			Value::Map(map) => map.clone(),
			_ => Map::default(),
		};
		let url = submission
			.0
			.request(arguments, ArgumentEncoding::Text)?
			.parts()
			.url()
			.clone();
		commands
			.entity(navigator)
			.queue_async(move |entity| async move {
				// the surface may close between the submission and this task
				if !entity.is_alive().await {
					return;
				}
				if let Err(err) = Navigator::navigate_to(entity, url).await {
					error!("submission failed: {err}");
				}
			});
		Ok(())
	}
}

#[cfg(all(test, feature = "compile", feature = "tui"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;

	/// Each count [`Act`] ran with.
	#[derive(Default, Resource)]
	struct Acts(Vec<u32>);

	/// A route with a side effect: it records the count it ran with.
	#[action(exchange)]
	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default)]
	async fn Act(
		/// How many times to act.
		#[param]
		count: u32,
		cx: ActionContext<Request>,
	) -> Result<String> {
		cx.world()
			.with(move |world: &mut World| {
				world.resource_mut::<Acts>().0.push(count)
			})
			.await;
		Ok(format!("acted {count}"))
	}

	/// A page holding nothing but a form over `act`.
	const FORM: &str =
		r#"<RouteForm route="act"><button>"Go"</button></RouteForm>"#;

	/// A surface onto a runtime serving `act` and a `page` holding a form
	/// over it, answering the `App` and the surface once its page is bound.
	async fn surface() -> (App, Entity, Entity) {
		surface_of(&[("page.bsx", FORM)], UVec2::new(60, 20)).await
	}

	/// A surface of `size` onto a runtime serving `act` and the `page` of
	/// `files`, answering the `App`, its root and the surface once its page
	/// is bound.
	async fn surface_of(
		files: &[(&str, &str)],
		size: UVec2,
	) -> (App, Entity, Entity) {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			RouterPlugin,
			RealtimeParsePlugin,
			PageHostPlugin,
			NavigatorPlugin,
		))
		.register_type::<Act>()
		.init_resource::<Acts>();
		app.finish();
		app.cleanup();
		let main = (
			"main.bsx",
			r#"<Router {HelpHandler}><Route path="act" {Act}/><Route path="page" {ScenePage{document:"page.bsx"}}/></Router>"#,
		);
		let files = core::iter::once(main)
			.chain(files.iter().copied())
			.collect::<Vec<_>>();
		let root = test_package::load_files(app.world_mut(), &files).await;
		let host = app
			.world_mut()
			.spawn(PageHost::open(root, "page", DoubleBuffer::new(size)))
			.id();
		app.world_mut()
			.entity_mut(host)
			.run_async_local_then(async |host| {
				PageHost::bound_page(&host).await
			})
			.await
			.unwrap();
		(app, root, host)
	}

	/// The surface's painted frame after one more frame.
	fn frame(app: &mut App, host: Entity) -> String {
		app.update();
		app.world()
			.get::<DoubleBuffer>(host)
			.unwrap()
			.current_buffer()
			.render_plain()
	}

	/// Update `app` until `done`, yielding between frames.
	async fn drive_until(app: &mut App, done: impl Fn(&mut App) -> bool) {
		for _ in 0..200 {
			if done(app) {
				return;
			}
			app.update();
			time_ext::sleep_millis(0).await;
		}
		panic!("never settled");
	}

	/// The one entity holding `T`.
	fn single<T: Component>(app: &mut App) -> Entity {
		app.world_mut()
			.query_filtered::<Entity, With<T>>()
			.single(app.world())
			.unwrap()
	}

	#[beet_core::test]
	async fn runs_the_route_only_on_submission() {
		let (mut app, root, host) = surface().await;
		// help answers with the route's required input missing, running nothing
		app.world_mut()
			.entity_mut(root)
			.exchange(Request::from_cli_str("act --help"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("<td>count</td><td>u32</td><td>yes</td>");
		// the form's controls are the route's declared inputs
		let draft = single::<RouteSubmission>(&mut app);
		app.world()
			.get::<RouteSubmission>(draft)
			.unwrap()
			.0
			.schema()
			.fields
			.iter()
			.map(|field| field.key.as_str())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["count"]);
		// an edit lands in the draft and runs nothing
		app.world_mut().get_mut::<Record>(draft).unwrap().value =
			value!({ "count": 4 });
		for _ in 0..5 {
			app.update();
		}
		app.world().resource::<Acts>().0.is_empty().xpect_true();
		// a submission runs it once, addressed as a link to it reads
		let form = form(&mut app);
		app.world_mut().trigger(Submit {
			form,
			values: Value::map(),
		});
		drive_until(&mut app, |app| {
			!app.world().resource::<Acts>().0.is_empty()
		})
		.await;
		app.world().resource::<Acts>().0.clone().xpect_eq(vec![4]);
		app.world()
			.get::<Navigator>(host)
			.unwrap()
			.current_url()
			.to_string()
			.xpect_contains("act?count=4");
	}

	/// The route's form element.
	fn form(app: &mut App) -> Entity {
		app.world_mut()
			.query::<(Entity, &Element)>()
			.iter(app.world())
			.find(|(_, element)| element.tag() == "form")
			.unwrap()
			.0
	}

	/// Whether `entity` is beneath an element of the class `class`.
	fn within_class(world: &World, entity: Entity, class: &str) -> bool {
		let mut next = Some(entity);
		while let Some(current) = next {
			if world
				.get::<Classes>(current)
				.is_some_and(|classes| classes.contains_selector(class))
			{
				return true;
			}
			next = world.get::<ChildOf>(current).map(ChildOf::parent);
		}
		false
	}

	/// A designer's knob, drawn by the body beside it.
	const KNOB: &str = r#"<U32Field name="count" default=1/>
<p>knob {$prop:count}</p>"#;

	/// A route's form beside a designer, both over a `count`.
	const FORM_AND_DESIGNER: &str = r#"<main>
	<RouteForm route="act"><button>"Go"</button></RouteForm>
	<Designer document="Knob.bsx" presets="knobs"/>
</main>"#;

	/// A form's submission stays apart from a designer's live editing on
	/// the same page: the open design's edit is drawn at once and runs
	/// nothing, the route's draft leaves the design as it stands, and a
	/// submission runs the route once with the draft's input alone.
	#[beet_core::test]
	async fn a_submission_stays_apart_from_live_editing() {
		let (mut app, _, host) = surface_of(
			&[
				("page.bsx", FORM_AND_DESIGNER),
				("Knob.bsx", KNOB),
				(
					"knobs/default.json",
					r#"{"schema":{"Ref":{"Document":"Knob.bsx"}},"value":{"count":2}}"#,
				),
			],
			UVec2::new(120, 80),
		)
		.await;
		frame(&mut app, host).xpect_contains("knob 2");
		// the designer's control edits the open design, drawn at once
		let knob = app
			.world_mut()
			.query::<(Entity, &ResolvedFieldPath)>()
			.iter(app.world())
			.filter(|(_, resolved)| resolved.field_path.to_string() == "count")
			.map(|(entity, _)| entity)
			.collect::<Vec<_>>()
			.into_iter()
			.find(|entity| {
				within_class(app.world(), *entity, "designer-editor")
			})
			.unwrap();
		*app.world_mut().get_mut::<Value>(knob).unwrap() = Value::Uint(7);
		for _ in 0..5 {
			app.update();
		}
		frame(&mut app, host).xpect_contains("knob 7");
		app.world().resource::<Acts>().0.is_empty().xpect_true();
		let draft = single::<RouteSubmission>(&mut app);
		app.world()
			.get::<Record>(draft)
			.unwrap()
			.value
			.get("count")
			.is_some_and(|count| *count == Value::Uint(7))
			.xpect_false();
		// the route's draft leaves the design as it stands
		app.world_mut().get_mut::<Record>(draft).unwrap().value =
			value!({ "count": 4 });
		for _ in 0..5 {
			app.update();
		}
		frame(&mut app, host).xpect_contains("knob 7");
		app.world().resource::<Acts>().0.is_empty().xpect_true();
		// a submission runs the route once, with the draft's count
		let form = form(&mut app);
		app.world_mut().trigger(Submit {
			form,
			values: Value::map(),
		});
		drive_until(&mut app, |app| {
			!app.world().resource::<Acts>().0.is_empty()
		})
		.await;
		app.world().resource::<Acts>().0.clone().xpect_eq(vec![4]);
	}
}
