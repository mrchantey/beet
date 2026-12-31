//! Help middleware that renders route documentation as a material widget.
//!
//! When the `--help` (or `?help`) param is present, [`HelpHandler`] collects the
//! scoped [`RouteTree`] into [`RouteEntry`] rows, each documenting the params
//! its [`ParamsPattern`] holds, exactly what a [`RejectUnknownParams`] url
//! space accepts for it, and renders the [`RouteList`] template. That listing has exactly one home: an unmatched path gets
//! [`ContextualNotFound`]'s small [`NotFoundPage`], which names the miss and
//! links here rather than enumerating the url space to whoever asked. Both go
//! through [`LivePage::respond`], so an ancestor layout (the document chrome)
//! wraps them exactly like any other route, and the one listing serves both the
//! CLI `<route> --help` and the web `?help` view. A command line asking it of
//! the whole entry reads a line per route instead ([`CliHelpPage`]).

use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
// the widget, not the `beet_net` store table
use beet_ui::prelude::Table;
use beet_ui::prelude::*;

/// Middleware that intercepts `--help`/`?help` and renders the scoped
/// [`RouteList`] through the layout.
#[action]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
pub async fn HelpHandler(
	/// List the routes beneath this one and the params each takes, rather
	/// than calling it.
	#[param]
	help: bool,
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let caller = cx.caller.clone();
	let (request, next) = cx.take();
	match help {
		true => HelpHandler::respond(&caller, &request).await,
		false => next.call(request).await,
	}
}

impl HelpHandler {
	/// Answer `request` for the help of the path it names: the subtree of
	/// `caller`'s url space beneath it, else the whole, each route beside the
	/// params it takes. A command line asking it of the whole entry reads the
	/// shorter [`CliHelpPage`].
	pub(crate) async fn respond(
		caller: &AsyncEntity,
		request: &Request,
	) -> Result<Response> {
		let path = request.path().clone();
		let parts = request.parts().clone();
		if CliHelpPage::is_asked(&parts) {
			return caller
				.with_state::<(AncestorQuery<&RouteTree>, Query<&DocMeta>), _>(
					|entity, (trees, metas)| {
						CliHelpPage::new(trees.get(entity)?, &metas)
							.xok::<BevyError>()
					},
				)
				.await??
				.respond(&Welcome::program(), &parts)
				.xok();
		}
		let is_root = path.is_empty();
		let mut listing = caller
			.with_state::<(
				AncestorQuery<(Entity, &RouteTree)>,
				Query<&ChildOf>,
			), Result<HelpListing>>(move |entity, (trees, ancestors)| {
				let (root, tree) = trees.get(entity)?;
				let subtree = tree.find_subtree(&path).unwrap_or(tree);
				HelpListing::new(subtree, root, &ancestors).xok()
			})
			.await??;
		// the launch knobs belong to the entry, not to a route, so only the
		// root help lists them
		if is_root {
			listing.launch = launch_params();
		}
		let root = spawn_route_list(caller, &parts, listing).await?;
		LivePage::respond(root, caller, parts).await
	}
}

/// The launch only knobs as the root help lists them: every
/// [`BootstrapConfig`] field but the [request rank](BootstrapConfig::REQUEST_RANK)
/// ones a server declares, none required since each has a default.
fn launch_params() -> Vec<RouteParam> {
	ParamContract::of::<BootstrapConfig>()
		.map(|contract| {
			contract
				.fields()
				.iter()
				.filter(|field| {
					!BootstrapConfig::REQUEST_RANK
						.contains(&field.flag().as_str())
				})
				.flat_map(RouteParam::rows)
				.map(|row| RouteParam {
					required: false,
					..row
				})
				.collect()
		})
		.unwrap_or_default()
}

/// Fallback handler for an unmatched path: renders the small [`NotFoundPage`],
/// pointing at the help of the nearest ancestor scene route, with a `NOT_FOUND`
/// status.
///
/// It does NOT render the listing itself. See [`NotFoundPage`] for why.
#[action]
pub(crate) async fn ContextualNotFound(
	cx: ActionContext<Request>,
) -> Result<Response> {
	let parts = cx.input.parts().clone();
	let root = NotFoundNotice::spawn_page(&cx.caller, &parts).await?;
	LivePage::respond(root, &cx.caller, parts).await
}

/// What [`NotFoundPage`] says: the path that missed, and the nearest ancestor
/// scene route whose help to send the caller to, if any.
#[derive(Debug, Default, Clone, PartialEq, Eq, Reflect)]
pub struct NotFoundNotice {
	/// The path that was not found.
	pub not_found_path: String,
	/// The nearest ancestor scene-route path whose help covers this miss, if
	/// any. `None` sends the caller to the root help.
	pub ancestor_path: Option<String>,
	/// Whether the url space serves that help, the page linking to none
	/// where no [`HelpHandler`] would answer it.
	pub serves_help: bool,
	/// The command listing the routes, ie `beet --help`, for a miss typed on
	/// the command line, which reads it in place of the link.
	pub command: Option<String>,
}

impl NotFoundNotice {
	/// Spawn the [`NotFoundPage`] for the path `parts` names, which `router`
	/// serves nothing at, ready for [`LivePage::prepare`] to wrap in the
	/// router's layouts: rendered and released for an http miss, bound live
	/// for a terminal one.
	pub(crate) async fn spawn_page(
		router: &AsyncEntity,
		parts: &RequestParts,
	) -> Result<Entity> {
		let path = parts.path().clone();
		let is_typed = parts.arrived_by() == ArrivedBy::CommandLine;
		let notice = router
			.with_state::<AncestorQuery<&RouteTree>, Result<_>>(
				move |entity, query| {
					nearest_ancestor_notice(query.get(entity)?, &path, is_typed)
						.xok()
				},
			)
			.await??;
		spawn_not_found(router, parts, notice).await
	}
}

/// What a help lists: the routes in scope, each with the params only it takes,
/// and the params every one of them inherits, listed once.
///
/// Partitioned by tree position from each route's [`ParamsPattern`], the
/// pattern a [`RejectUnknownParams`] url space checks a request against, so the
/// help documents exactly the params a strict server accepts: a route's own and
/// its steps' beneath it, a subtree extractor at or above the url space root
/// once under "Inherited params", and one between the root and the route
/// beneath that route.
#[derive(Default)]
pub(crate) struct HelpListing {
	/// One row per route, the `help` route itself excluded.
	entries: Vec<RouteEntry>,
	/// The params declared at or above the url space root, by the router's
	/// middleware or the server.
	inherited: Vec<ParamsGroup>,
	/// The launch only knobs, on the root help alone.
	launch: Vec<RouteParam>,
}

impl HelpListing {
	/// Every route in `tree` a help lists: all but the `help` route itself.
	pub fn routes(tree: &RouteTree) -> Vec<&ActionNode> {
		tree.flatten_nodes()
			.into_iter()
			.filter(|node| {
				node.path.annotated_path().last_segment() != Some("help")
			})
			.collect()
	}

	/// The listing of every route in `tree`, the `help` route excluded, in the
	/// url space headed by `root`.
	fn new(
		tree: &RouteTree,
		root: Entity,
		ancestors: &Query<&ChildOf>,
	) -> Self {
		let above = ancestors
			.iter_ancestors_inclusive(root)
			.collect::<HashSet<_>>();
		let routes = Self::routes(tree);
		// an extractor at or above the root is above every listed route, so it
		// is listed once, beneath them all
		let mut shared: Vec<(&ParamsExtractor, Vec<&ParamField>)> = Vec::new();
		for (extractor, params) in
			routes.iter().flat_map(|node| node.params.inherited())
		{
			if above.contains(&extractor.entity)
				&& !shared.iter().any(|(listed, _)| *listed == extractor)
			{
				shared.push((extractor, params));
			}
		}
		let mut listed = HashSet::default();
		let inherited = ParamsGroup::collect(shared, &mut listed);
		let entries = routes
			.into_iter()
			.map(|node| RouteEntry::new(node, &above, listed.clone()))
			.collect();
		Self {
			entries,
			inherited,
			..default()
		}
	}
}

/// A single route row in the [`RouteList`], flattened from an [`ActionNode`] into
/// the render-friendly shape the template consumes.
#[derive(Debug, Default, Clone, PartialEq, Eq, Reflect)]
pub(crate) struct RouteEntry {
	/// The route path with a leading slash, eg `/counter/increment`.
	pub href: String,
	/// Whether following the path opens it: a `GET` with nothing to fill in.
	/// A link sends no other method, and a pattern such as `/blog/:slug` is no
	/// address.
	pub opens: bool,
	/// A kind tag rendered beside the path, eg `scene` or an HTTP method.
	pub tag: Option<String>,
	/// Detail rows (`label`, `value`): description, input/output types.
	pub details: Vec<(String, String)>,
	/// The positionals its path captures in pattern order, then the route's
	/// own flags and its steps', rendered as a table beneath the details.
	pub params: Vec<RouteParam>,
	/// The params it inherits from an extractor between the url space root and
	/// itself, ie a server on a `serve` route.
	pub inherited: Vec<ParamsGroup>,
}

impl RouteEntry {
	/// Flatten one [`ActionNode`] into a row: path + kind tag, the detail rows
	/// (description, non-trivial input/output types), its captures and own
	/// params, then
	/// those a subtree extractor below the url space root (`above` holding
	/// the root and its ancestors) adds, skipping any param `listed` already
	/// names.
	fn new(
		node: &ActionNode,
		above: &HashSet<Entity>,
		mut listed: HashSet<String>,
	) -> Self {
		let path = node.path.annotated_path().to_string();
		let tag = if node.is_scene() {
			Some("scene".to_string())
		} else {
			node.method.as_ref().map(|method| method.to_string())
		};

		let mut details: Vec<(String, String)> = Vec::new();
		// what renders a page says nothing of the page, so only a page's own
		// description is one
		let description = match node.is_scene() {
			true => node.description.as_deref(),
			false => node.description(),
		};
		if let Some(description) = description {
			details.push((
				"description".into(),
				str_ext::unlinked(description.trim()),
			));
		}
		// only show input/output for non-trivial, non-exchange, non-scene
		// routes, an exchange sequence's step outcome an exchange too
		let is_trivial =
			node.meta.input_is::<()>() && node.meta.output_is::<()>();
		let is_exchange = (node.meta.input_is::<Request>()
			|| node.meta.input_is::<RequestParts>())
			&& (node.meta.output_is::<Response>()
				|| node.meta.output_is::<Outcome<Request, Response>>());
		if !is_trivial && !is_exchange && !node.is_scene() {
			details.push((
				"input".into(),
				node.meta.input().type_name().to_string(),
			));
			details.push((
				"output".into(),
				node.meta.output().type_name().to_string(),
			));
		}
		if node.params.takes_any() {
			details.push((
				"forwards".into(),
				"any other param, to the program it runs".into(),
			));
		}

		// its own params and its steps', once each by name
		let own = node.params.own_flags().collect::<Vec<_>>();
		listed.extend(own.iter().map(|field| field.flag().to_string()));
		let inherited = ParamsGroup::collect(
			node.params
				.inherited()
				.filter(|(extractor, _)| !above.contains(&extractor.entity)),
			&mut listed,
		);

		Self {
			href: format!("/{path}"),
			opens: node.path.is_static()
				&& matches!(node.method, None | Some(HttpMethod::Get)),
			tag,
			details,
			params: node
				.path
				.iter()
				.filter(|segment| !segment.is_static())
				.map(|segment| {
					RouteParam::captured(
						segment,
						node.params.path_param(segment.name()),
					)
				})
				.chain(own.into_iter().flat_map(RouteParam::rows))
				.collect(),
			inherited,
		}
	}
}

/// The params one extractor above a route takes, ie a server's bind knobs,
/// listed under the extractor's name.
#[derive(Debug, Default, Clone, PartialEq, Eq, Reflect)]
pub(crate) struct ParamsGroup {
	/// The extractor, ie `CliServer`.
	pub extractor: String,
	/// Its params, sorted by name.
	pub params: Vec<RouteParam>,
}

impl ParamsGroup {
	/// One group per extractor, each param once: a param `listed` already names
	/// is skipped, and a group left empty dropped.
	fn collect<'a>(
		groups: impl IntoIterator<Item = (&'a ParamsExtractor, Vec<&'a ParamField>)>,
		listed: &mut HashSet<String>,
	) -> Vec<Self> {
		groups
			.into_iter()
			.filter_map(|(extractor, params)| {
				let params = params
					.into_iter()
					.filter(|field| listed.insert(field.flag().to_string()))
					.flat_map(RouteParam::rows)
					.collect::<Vec<_>>();
				(!params.is_empty()).then(|| Self {
					extractor: extractor.name.to_string(),
					params,
				})
			})
			.collect()
	}
}

/// One row of a route's params table: a CLI flag / query param or a segment of
/// its path, with its concrete type and whether it must be supplied.
#[derive(Debug, Default, Clone, PartialEq, Eq, Reflect)]
pub(crate) struct RouteParam {
	/// The param name, eg `out-dir` in `--out-dir=…`, or a path's segment as
	/// its pattern spells it, eg `*package`.
	pub name: String,
	/// How the param is written, eg `String` or `a YYYY-MM-DD date`, empty
	/// for a segment only the scene names, whose reader types it.
	pub kind: String,
	/// Whether the param must be supplied.
	pub required: bool,
	/// A single-character short flag, if any (eg `r` for `-r`).
	pub short: Option<String>,
	/// The param description, if any.
	pub description: Option<String>,
	/// What an absent param leaves, if declared, ie a `$param:` binding's
	/// `=init`.
	pub default: Option<String>,
}

impl RouteParam {
	/// A default as its flag is written, ie `example.com` or `7`: a scalar
	/// other than `false`, which every absent flag already is. A composite
	/// default reads as no flag's spelling, so it is left out.
	fn written_default(value: &Value) -> Option<String> {
		match value {
			Value::Str(_)
			| Value::Int(_)
			| Value::Uint(_)
			| Value::Float(_)
			| Value::Bool(true) => Some(value.to_string()),
			_ => None,
		}
	}

	/// The row of the dynamic `segment` of a route's path, typed and described
	/// by the action's `declared` path param, or by name alone where the scene
	/// captures it.
	fn captured(
		segment: &PathPatternSegment,
		declared: Option<&ParamField>,
	) -> Self {
		Self {
			name: segment.to_string_annotated(),
			kind: declared
				.map(|field| field.kind().to_string())
				.unwrap_or_default(),
			required: !segment.modifier().is_optional(),
			description: declared
				.and_then(ParamField::description)
				.map(String::from),
			..default()
		}
	}

	/// The rows `field` lists as: itself, or for a dotted group one row per
	/// member at any depth, ie `theme.primary`, required only where every
	/// group above it is.
	fn rows(field: &ParamField) -> Vec<Self> {
		let row = Self {
			name: field.flag().to_string(),
			kind: field.kind().to_string(),
			required: field.is_required(),
			short: field.short().map(|short| short.to_string()),
			description: field.description().map(String::from),
			default: field.default_value().and_then(Self::written_default),
		};
		let members = field.members();
		if members.is_empty() {
			return vec![row];
		}
		members
			.iter()
			.flat_map(Self::rows)
			.map(|member| Self {
				name: format!("{}.{}", row.name, member.name),
				required: row.required && member.required,
				..member
			})
			.collect()
	}
}

/// The help view: a material list of [`RouteEntry`] rows under an "Available
/// routes" heading, the [`ParamsGroup`]s every route inherits under "Inherited
/// params", and on the root help the launch only knobs under "Launch".
///
/// One template for both the CLI `--help` and the web `?help`, and the ONE place
/// the url space is enumerated: an unmatched path gets [`NotFoundPage`], which
/// links here instead of repeating it. The document chrome
/// (head/sidebar/footer) is the ancestor layout's job, applied by
/// [`LivePage::respond`], so this widget only owns the route listing. The list is
/// a bare fragment that inherits the page `Background`, not a `.card-filled`
/// surface, so the help reads as the conservative page base, the same near-black
/// page as the regular site, rather than a lighter, tinted card tone.
#[template]
pub fn RouteList(
	entries: Vec<RouteEntry>,
	inherited: Vec<ParamsGroup>,
	launch: Vec<RouteParam>,
) -> impl Bundle {
	let items: Vec<_> = entries.into_iter().map(route_entry_item).collect();
	let inherited = (!inherited.is_empty()).then(|| inherited_list(inherited));
	let launch = (!launch.is_empty()).then(|| launch_list(launch));
	rsx! {
		<>
			<h2 {Classes::new([classes::TEXT_HEADLINE_SMALL])}>"Available routes"</h2>
			<ul>{items}</ul>
			{inherited}
			{launch}
		</>
	}
}

/// The params every listed route inherits, grouped by extractor.
fn inherited_list(groups: Vec<ParamsGroup>) -> impl Bundle {
	let groups: Vec<_> = groups.into_iter().map(params_group).collect();
	rsx! {
		<>
			<h2 {Classes::new([classes::TEXT_HEADLINE_SMALL])}>"Inherited params"</h2>
			<p>"Taken by every route above, read by the middleware or server declaring them."</p>
			{groups}
		</>
	}
}

/// One extractor's params: its name, then their table.
fn params_group(group: ParamsGroup) -> impl Bundle {
	rsx! {
		<>
			<p>"from "<strong>{group.extractor}</strong></p>
			{params_table(group.params)}
		</>
	}
}

/// The knobs the launch reads before the entry builds, each from its flag or
/// its `BEET_` variable.
fn launch_list(params: Vec<RouteParam>) -> impl Bundle {
	rsx! {
		<>
			<h2 {Classes::new([classes::TEXT_HEADLINE_SMALL])}>"Launch"</h2>
			<p>"Read by the launch before the entry builds, each from its flag or its BEET_ variable, ie --replica or BEET_REPLICA."</p>
			{params_table(params)}
		</>
	}
}

/// The not-found view: the path that missed, and one link to the route listing
/// that covers it where the url space serves one. Nothing else.
///
/// Deliberately small, and deliberately not the listing. This used to render the
/// whole [`RouteList`], which made an unmatched path the dearest route on a site:
/// `beet.org`'s 404 was a 147 KB document of 62 route rows, 13 MB of in-flight
/// memory against 6.2 MB for a real page, and ~100 concurrent probes for one of
/// them is what OOM-killed the box on 2026-09-30. It also handed every scanner a
/// map of the url space for the cost of one wrong guess. The listing keeps one
/// home, `?help` / `--help`, which this links to — scoped to the nearest
/// ancestor scene route when there is one, so the link lands on the help that
/// actually covers the miss.
#[template]
pub fn NotFoundPage(notice: NotFoundNotice) -> impl Bundle {
	let not_found_href = format!("/{}", notice.not_found_path);
	// the help that covers this miss: the ancestor scene route's, else the root's
	let (help_href, help_label) = match &notice.ancestor_path {
		Some(ancestor) => (format!("/{ancestor}?help"), format!("/{ancestor}")),
		None => ("/?help".to_string(), "this site".to_string()),
	};
	let command = notice.command.clone().map(|command| {
		rsx! { <p><code>{command}</code>" lists the routes."</p> }
	});
	let is_linked = notice.serves_help && notice.command.is_none();
	let help = is_linked.then(|| {
		rsx! {
			<p>
				"See the routes "
				<a href=help_href>{format!("{help_label} serves")}</a>
				"."
			</p>
		}
	});
	rsx! {
		<>
			<h2 {Classes::new([classes::TEXT_HEADLINE_SMALL])}>"Not found"</h2>
			<p {Classes::new([classes::ERROR_TEXT])}>
				"Route "
				<a href=not_found_href.clone()>{not_found_href}</a>
				" not found."
			</p>
			{help}
			{command}
		</>
	}
}

/// One route row: the path heading with its kind tag, a nested detail list,
/// its own params table and one per extractor only it inherits from.
fn route_entry_item(entry: RouteEntry) -> impl Bundle {
	let RouteEntry {
		href,
		opens,
		tag,
		details,
		params,
		inherited,
	} = entry;
	// the kind tag (eg `[scene]`/`[GET]`) folds into the heading text so the row
	// stays a single link plus a flat detail list.
	let tag = tag.map(|tag| format!(" [{tag}]")).unwrap_or_default();
	let details: Vec<_> = details
		.into_iter()
		.map(|(label, value)| {
			rsx! { <li><strong>{format!("{label}:")}</strong>" "{code_spans(&value)}</li> }
		})
		.collect();
	let inherited: Vec<_> = inherited.into_iter().map(params_group).collect();
	let link = opens.then(|| rsx! { <a href=href.clone()>{href.clone()}</a> });
	let path = (!opens).then(|| rsx! { <code>{href}</code> });
	rsx! {
		<li>
			{link}
			{path}
			{tag}
			{(!details.is_empty()).then(|| rsx! { <ul>{details}</ul> })}
			{(!params.is_empty()).then(|| params_table(params))}
			{inherited}
		</li>
	}
}

/// A route's params as a table: name (with any short flag), the concrete `kind`
/// (Rust type), whether it is required, and a default and a description column
/// when any param carries one.
fn params_table(params: Vec<RouteParam>) -> impl Bundle {
	let with_default = params.iter().any(|param| param.default.is_some());
	let with_desc = params.iter().any(|param| param.description.is_some());
	let rows: Vec<_> = params
		.into_iter()
		.map(|param| {
			let RouteParam {
				name,
				kind,
				required,
				short,
				description,
				default,
			} = param;
			// fold a short flag into the name cell, eg `release (-r)`
			let name = match short {
				Some(short) => format!("{name} (-{short})"),
				None => name,
			};
			let required = if required { "yes" } else { "no" };
			let default_cell = with_default
				.then(|| rsx! { <td>{default.unwrap_or_default()}</td> });
			let desc_cell = with_desc.then(
				|| rsx! { <td>{code_spans(&description.unwrap_or_default())}</td> },
			);
			rsx! {
				<tr>
					<td>{name}</td>
					<td>{kind}</td>
					<td>{required.to_string()}</td>
					{default_cell}
					{desc_cell}
				</tr>
			}
		})
		.collect();
	let default_header = with_default.then(|| rsx! { <th>"default"</th> });
	let desc_header = with_desc.then(|| rsx! { <th>"description"</th> });
	rsx! {
		<Table>
			<tr slot="head">
				<th>"name"</th>
				<th>"kind"</th>
				<th>"required"</th>
				{default_header}
				{desc_header}
			</tr>
			{rows}
		</Table>
	}
}

/// A doc comment's text, each span between backticks set as `<code>` so a page
/// shows no raw marks. A mark that closes nothing stays as it is written.
fn code_spans(text: &str) -> impl Bundle {
	let parts: Vec<_> = text.split('`').collect();
	let last = parts.len() - 1;
	let spans: Vec<_> = parts
		.into_iter()
		.enumerate()
		.map(|(i, part)| {
			let is_marked = i % 2 == 1;
			match is_marked && i < last {
				true => rsx! { <code>{part.to_string()}</code> }.any_bundle(),
				false if is_marked => {
					OnSpawn::insert(Value::str(format!("`{part}")))
				}
				false => OnSpawn::insert(Value::str(part)),
			}
		})
		.collect();
	rsx! { <>{spans}</> }
}

/// Spawn the [`RouteList`] inside a themed page as an ephemeral render root,
/// returning its id.
///
/// The `<RouteList>` is wrapped in a [`PageClasses`] root (`PAGE` plus the
/// resolved color scheme) so a bare render with no host layout (the dev CLI
/// `--help`, where the entry declares no `Layout`) resolves the scheme's
/// `Background` base (the conservative page tone) and its foreground, rather than
/// the black-on-black light `:root` fallback. The list inherits that same neutral
/// `Background` on both the web and the terminal, reading as the regular site's
/// near-black page rather than a lighter card surface. A site that renders the
/// help through its own layout simply nests the same scheme, which resolves
/// identically.
///
/// Built through `spawn_template` so the widget's slots and lifecycle resolve,
/// then marked a [`PageRoot`] so [`LivePage::respond`] walks
/// it (wrapping it in any ancestor layout) and despawns it after rendering.
async fn spawn_route_list(
	caller: &AsyncEntity,
	parts: &RequestParts,
	listing: HelpListing,
) -> Result<Entity> {
	let parts = parts.clone();
	let HelpListing {
		entries,
		inherited,
		launch,
	} = listing;
	let anchor = caller.id();
	caller
		.world()
		.with(move |world: &mut World| {
			spawn_page(
				world,
				anchor,
				&parts,
				rsx! { <RouteList entries=entries inherited=inherited launch=launch/> },
			)
		})
		.await
}

/// Spawn the [`NotFoundPage`] the same way, so the small view wears the same
/// chrome as the listing it links to, marked with the [`PageStatus`] it
/// answers with.
async fn spawn_not_found(
	caller: &AsyncEntity,
	parts: &RequestParts,
	notice: NotFoundNotice,
) -> Result<Entity> {
	let parts = parts.clone();
	let anchor = caller.id();
	caller
		.world()
		.with(move |world: &mut World| {
			let page = spawn_page(
				world,
				anchor,
				&parts,
				rsx! { <NotFoundPage notice=notice/> },
			)?;
			world
				.entity_mut(page)
				.insert(PageStatus(StatusCode::NOT_FOUND));
			page.xok()
		})
		.await
}

/// Spawn `body` inside a themed [`PageClasses`] root marked a [`PageRoot`],
/// the shared tail of the two views above, a scope of the router `anchor`
/// answers for so it wears that router's theme.
fn spawn_page(
	world: &mut World,
	anchor: Entity,
	parts: &RequestParts,
	body: impl Bundle,
) -> Result<Entity> {
	let page = (
		PageClasses::resolve(
			parts,
			AncestorQuery::world_get::<Theme>(world, anchor),
		)?,
		OnSpawn::insert_option(PageClasses::user_scheme(parts)),
		ScopeOf(anchor),
	);
	let mut entity = world.spawn_template(rsx! { <div {page}>{body}</div> })?;
	let id = entity.id();
	PageRoot::insert(&mut entity, vec![id]);
	id.xok()
}

/// Walk path segments from longest to shortest prefix, naming the first ancestor
/// that matches a scene route, so the not-found link lands on the help that
/// covers the miss rather than always on the root's.
///
/// Builds no [`RouteEntry`] rows: a miss costs a tree lookup, not a flatten of
/// the whole url space.
fn nearest_ancestor_notice(
	tree: &RouteTree,
	segments: &[SmolStr],
	is_typed: bool,
) -> NotFoundNotice {
	let ancestor_path = (1..segments.len()).rev().find_map(|length| {
		let prefix = &segments[..length];
		tree.find(prefix)
			.filter(|node| node.is_scene())
			.map(|_| prefix.join("/"))
	});
	// the command line's own spelling of the same help
	let command = (is_typed && tree.serves_help()).then(|| {
		let route = ancestor_path.iter().map(|path| format!(" {path}"));
		format!("{}{} --help", Welcome::program(), route.collect::<String>())
	});
	NotFoundNotice {
		not_found_path: segments.join("/"),
		ancestor_path,
		serves_help: tree.serves_help_page(),
		command,
	}
}

#[cfg(test)]
mod test {
	use super::*;
	#[allow(unused)]
	use beet_net::prelude::*;

	fn router_world() -> World { (AsyncPlugin, RouterPlugin).into_world() }

	/// Request `path` (CLI form), negotiating HTML, returning the rendered body.
	async fn help_body(world: &mut World, root: Entity, path: &str) -> String {
		help_as(world, root, path, MediaType::Html).await
	}

	/// Request `path` (CLI form), negotiating `media`, returning the body.
	async fn help_as(
		world: &mut World,
		root: Entity,
		path: &str,
		media: MediaType,
	) -> String {
		world
			.entity_mut(root)
			.exchange(
				Request::from_cli_str(path)
					.with_header::<header::Accept>(vec![media]),
			)
			.await
			.unwrap_str()
			.await
	}

	/// The flag a step of the `audit` sequence reads.
	#[derive(Reflect)]
	#[allow(dead_code)]
	struct HelpAuditParams {
		/// Repair what the audit finds.
		fix: bool,
	}

	/// The flag [`VerboseLogger`] reads.
	#[derive(Reflect)]
	#[allow(dead_code)]
	struct VerboseParams {
		/// Log every request.
		verbose: bool,
	}

	/// Stands in for a command.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Command(_cx: ActionContext<Request>) -> Result<Response> {
		Response::ok().xok()
	}

	/// The planning flags a deploy shares with other commands.
	#[derive(Reflect)]
	#[allow(dead_code)]
	struct PlanParams {
		/// Plan without applying.
		dry_run: bool,
	}

	/// Stands in for a deploy command.
	// one inline param and a group, both listed as its own
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Deploy(
		/// Deploy as an administrator.
		#[param]
		elevated: bool,
		plan: Params<PlanParams>,
	) -> Result<Response> {
		let _ = (elevated, plan.dry_run);
		Response::ok().xok()
	}

	/// Stands in for an extractor above one route alone, ie a server on `serve`.
	#[derive(Default, Component)]
	#[component(on_add = SubtreeParams::declare::<VerboseLogger, VerboseParams>)]
	struct VerboseLogger;

	/// A strict CLI: a [`CliServer`] over a router with help and a `stack`
	/// group whose `deploy` takes `--elevated --dry-run`, whose `audit` step
	/// declares [`HelpAuditParams`] and whose `serve` carries a [`VerboseLogger`].
	/// Returns the router.
	fn spawn_cli(world: &mut World) -> Entity {
		let audit_step =
			Action::<Request, Outcome<Request, Response>>::new_pure(
				|cx: ActionContext<Request>| Outcome::Pass(cx.take()).xok(),
			);
		let root = world
			.spawn((CliServer::default(), children![(
				(Router, HelpHandler::default()),
				children![(PathPartial::new("stack"), children![
					route::exchange("deploy", Deploy),
					(PathPartial::new("audit"), ExchangeSequence, children![(
						audit_step,
						RouteParams::new::<HelpAuditParams>()
					)]),
					(route::exchange("serve", Command), VerboseLogger),
				])]
			)]))
			.flush();
		world.entity(root).get::<Children>().unwrap()[0]
	}

	/// Every param a strict server accepts for a route, its own, its steps'
	/// and those declared above it, is documented by that route's help.
	#[beet_core::test]
	async fn help_lists_every_param_a_strict_server_accepts() {
		let mut world = router_world();
		let router = spawn_cli(&mut world);
		let routes = RouteTree::of(&world, router)
			.unwrap()
			.flatten_nodes()
			.into_iter()
			.map(|node| {
				let names = node
					.params
					.flag_fields()
					.map(|field| field.flag().to_string())
					.collect::<Vec<_>>();
				(node.path.annotated_path().to_string(), names)
			})
			.collect::<Vec<_>>();
		// the fixture exercises every kind of extractor
		routes
			.iter()
			.flat_map(|(_, names)| names.iter())
			.collect::<HashSet<_>>()
			.xmap(|names| {
				[
					"elevated",
					"fix",
					"verbose",
					"help",
					"color-scheme",
					"accept",
					"server",
				]
				.iter()
				.all(|name| names.contains(&name.to_string()))
			})
			.xpect_true();
		for (path, names) in routes {
			let body =
				help_body(&mut world, router, &format!("{path} --help")).await;
			names.iter().fold(body, |body, name| {
				body.xpect_contains(format!("<td>{name}"))
			});
		}
	}

	/// A scene route lists the render step's params, declared by its exchange
	/// adapter with no collector knowledge of the type.
	#[beet_core::test]
	async fn scene_route_lists_the_render_params() {
		let mut world = router_world();
		let root = world
			.spawn((Router::with_defaults(), children![
				render_action::fixed_func_route(
					"about",
					|| rsx! { <p>"about"</p> }
				),
			]))
			.flush();
		help_body(&mut world, root, "about --help")
			.await
			.xpect_contains("<td>root")
			.xpect_contains("<td>media-ingest");
	}

	/// The root help lists the launch only knobs once, and never the request
	/// rank ones a server declares.
	#[beet_core::test]
	async fn root_help_lists_the_launch() {
		let mut world = router_world();
		let router = spawn_cli(&mut world);
		let body = help_as(&mut world, router, "--help", MediaType::Html)
			.await
			.xpect_contains("<td>replica");
		body.matches(">Launch<").count().xpect_eq(1);
		body.matches(">Inherited params<").count().xpect_eq(1);
		help_as(&mut world, router, "stack --help", MediaType::Markdown)
			.await
			.xnot()
			.xpect_contains("## Launch");
	}

	/// A scoped help lists each route's own params beneath it, those only one
	/// route inherits beside its own, and those every route inherits once.
	#[beet_core::test]
	async fn help_page_groups_params_by_extractor() {
		let mut world = router_world();
		let router = spawn_cli(&mut world);
		help_as(&mut world, router, "stack --help", MediaType::Markdown)
			.await
			.xpect_snapshot();
	}

	#[beet_core::test]
	async fn help_lists_routes() {
		let mut world = router_world();
		let root = world
			.spawn((Router::with_defaults(), children![
				(
					FieldRef::new("count"),
					route::exchange("increment", Increment)
				),
				(
					FieldRef::new("count"),
					route::exchange("decrement", Decrement)
				),
			]))
			.flush();

		help_body(&mut world, root, "--help")
			.await
			.xpect_contains("Available routes")
			.xpect_contains("/increment")
			.xpect_contains("/decrement")
			// the help route itself is excluded
			.xnot()
			.xpect_contains("/help");
	}

	/// REGRESSION (39.1): the `main.bsx` markup shape — a bare [`Router`] with an
	/// explicitly declared [`HelpHandler`], no `with_defaults` — must answer a
	/// root `--help` rather than falling through to a matched action.
	#[beet_core::test]
	async fn explicit_help_handler_on_bare_router() {
		let mut world = router_world();
		let root = world
			.spawn(((Router, HelpHandler::default()), children![(
				FieldRef::new("count"),
				route::exchange("increment", Increment)
			)]))
			.flush();

		help_body(&mut world, root, "--help")
			.await
			.xpect_contains("Available routes")
			.xpect_contains("/increment");
	}

	/// REGRESSION: a bare `Router` — the markup form, eg the beet cli's own
	/// `main.bsx` — answers `--help` too, and a command's own `--help` lists that
	/// command's params rather than running its action. [`HelpHandler`] used to be
	/// spelled out by `Router::with_defaults` alone, so `beet build-wasm --help`
	/// dispatched straight into the action's "--out is required" error.
	#[beet_core::test]
	async fn bare_router_scopes_help_to_a_command() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct BuildParams {
			out: Option<String>,
		}
		/// Stands in for a command that errors without its required param.
		#[action]
		#[derive(Default, Clone, Component, Reflect)]
		#[reflect(Component)]
		async fn RequiresOut(
			_cx: ActionContext<RequestParts>,
		) -> Result<String> {
			bevybail!("--out is required")
		}

		let mut world = router_world();
		let root = world
			.spawn(((Router, HelpHandler::default()), children![
				(
					route::exchange("build", RequiresOut),
					RouteParams::new::<BuildParams>()
				),
				render_action::fixed_func_route(
					"about",
					|| rsx! { <p>"about"</p> }
				),
			]))
			.flush();

		// `unwrap_str` panics on a non-ok status, so reaching the body at all
		// proves the help intercepted before the action ran.
		help_body(&mut world, root, "build --help")
			.await
			.xpect_contains("/build")
			.xpect_contains("out")
			// scoped to the command: the sibling route is not listed
			.xnot()
			.xpect_contains("about");
	}

	/// The web `?help` query form routes through the same template as the CLI
	/// `--help`: one [`RouteList`] serves both surfaces.
	#[beet_core::test]
	async fn web_help_query_renders_same_route_list() {
		let mut world = router_world();
		let root = world
			.spawn((Router::with_defaults(), children![(
				FieldRef::new("count"),
				route::exchange("increment", Increment)
			)]))
			.flush();

		world
			.entity_mut(root)
			.exchange(
				Request::get("?help")
					.with_header::<header::Accept>(vec![MediaType::Html]),
			)
			.await
			.unwrap_str()
			.await
			.xpect_contains("Available routes")
			.xpect_contains("/increment");
	}

	#[beet_core::test]
	async fn help_shows_nested_routes() {
		let mut world = router_world();
		let root = world
			.spawn((Router::with_defaults(), children![(
				render_action::fixed_func_route("counter", || {
					Element::new("p").with_inner_text("counter")
				}),
				children![(
					FieldRef::new("count"),
					route::exchange("increment", Increment)
				)],
			)]))
			.flush();

		help_body(&mut world, root, "--help")
			.await
			.xpect_contains("/counter/increment");
	}

	#[beet_core::test]
	async fn help_scopes_to_subcommand() {
		let mut world = router_world();
		let root = world
			.spawn((Router::with_defaults(), children![
				(
					render_action::fixed_func_route("counter", || {
						Element::new("p").with_inner_text("counter")
					}),
					children![(
						FieldRef::new("count"),
						route::exchange("increment", Increment)
					)],
				),
				render_action::fixed_func_route(
					"about",
					|| rsx! { <p>"about"</p> }
				),
			]))
			.flush();

		// `counter --help` lists only the counter subtree, not sibling routes
		help_body(&mut world, root, "counter --help")
			.await
			.xpect_contains("increment")
			.xnot()
			.xpect_contains("about");
	}

	#[beet_core::test]
	async fn help_renders_param_table_with_concrete_type() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct TypedBuildParams {
			out_dir: Option<String>,
			release: bool,
		}
		let mut world = router_world();
		let root = world
			.spawn((Router::with_defaults(), children![(
				render_action::fixed_func_route("build", || {
					rsx! { <p>"build"</p> }
				}),
				RouteParams::new::<TypedBuildParams>(),
			)]))
			.flush();

		help_body(&mut world, root, "--help")
			.await
			// the kebab-cased param name and the table column headers
			.xpect_contains("out-dir")
			.xpect_contains("kind")
			.xpect_contains("required")
			// the short Rust type, not the `single` arity
			.xpect_contains("String")
			.xnot()
			.xpect_contains("kind:single")
			.xnot()
			.xpect_contains("alloc::");
	}

	#[beet_core::test]
	async fn help_shows_input_output_types() {
		let mut world = router_world();
		let root = world
			.spawn((Router::with_defaults(), children![(
				FieldRef::new("value"),
				route::exchange("add", AddField)
			)]))
			.flush();

		// add takes i64 input and returns i64
		help_body(&mut world, root, "--help")
			.await
			.xpect_contains("i64");
	}

	#[beet_core::test]
	async fn help_includes_scenes() {
		let mut world = router_world();
		let root = world
			.spawn((Router::with_defaults(), children![
				render_action::fixed_func_route(
					"about",
					|| rsx! { <p>"about"</p> }
				),
				(
					FieldRef::new("count"),
					route::exchange("increment", Increment)
				),
			]))
			.flush();

		help_body(&mut world, root, "--help")
			.await
			// scene routes carry a [scene] tag, actions still appear
			.xpect_contains("about")
			.xpect_contains("[scene]")
			.xpect_contains("increment");
	}

	/// The help view renders through the ancestor layout: the document chrome
	/// (here a `<main>` from the layout) wraps the route list.
	#[beet_core::test]
	async fn help_renders_through_layout() {
		#[template]
		fn HelpShell() -> impl Bundle {
			rsx! {
				<html>
					<head><meta charset="utf-8"/></head>
					<body><main><slot/></main></body>
				</html>
			}
		}

		let mut app = App::new().with_plugins((AsyncPlugin, RouterPlugin));
		app.install_types::<HelpShell>();
		let world = app.world_mut();
		let root = world
			.spawn((
				Router::with_defaults(),
				Layout::of::<HelpShell>(),
				children![(
					FieldRef::new("count"),
					route::exchange("increment", Increment)
				)],
			))
			.flush();

		help_body(world, root, "--help")
			.await
			// the layout chrome wraps the route list content
			.xpect_contains("<meta charset=\"utf-8\"")
			.xpect_contains("<main>")
			.xpect_contains("Available routes")
			.xpect_contains("/increment");
	}

	/// A path a link cannot open, ie the beacon's `POST` or a pattern, is
	/// listed as text, and what a description marks as code is set as code.
	#[beet_core::test]
	async fn links_only_what_a_link_opens() {
		let mut world = router_world();
		let root = world
			.spawn((Router::with_defaults(), children![
				(
					FieldRef::new("count"),
					route::exchange("increment", Increment)
				),
				(
					FieldRef::new("count"),
					route::exchange("page/:name", Increment)
				),
				(
					FieldRef::new("count"),
					route::exchange("beacon", Increment),
					HttpMethod::Post,
					RouteDescription("counts a `view` of a page".into())
				)
			]))
			.flush();

		help_as(&mut world, root, "--help", MediaType::Html)
			.await
			.xpect_contains("href=\"/increment\"")
			.xpect_contains("/beacon")
			.xpect_contains("/page/:name")
			.xpect_contains(">view</code>")
			.xnot()
			.xpect_contains("href=\"/beacon\"")
			.xnot()
			.xpect_contains("href=\"/page");
	}

	#[beet_core::test]
	async fn not_found_links_to_the_listing_without_repeating_it() {
		let mut world = router_world();
		let root = world
			.spawn((Router::with_defaults(), children![(
				FieldRef::new("count"),
				route::exchange("increment", Increment)
			)]))
			.flush();

		// not-found responds 404, so take the body directly rather than via the
		// ok-only `unwrap_str`.
		world
			.entity_mut(root)
			.exchange(
				Request::get("nonexistent")
					.with_header::<header::Accept>(vec![MediaType::Html]),
			)
			.await
			.text()
			.await
			.unwrap()
			.xpect_contains("not found")
			.xpect_contains("?help")
			// the url space is NOT enumerated: the route the caller missed
			// should not hand them the one they did not ask for
			.xnot()
			.xpect_contains("Available routes")
			.xnot()
			.xpect_contains("/increment");
	}
}
