//! `<RouteTool/>`: a route of the url space surrounding an agent, as one of
//! its tools.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;

/// A route of the url space surrounding the agent, ie `eval/grade`, as one of
/// the agent's tools: a route in the agent's own url space at the same path, so
/// the tool's name is the verb a person runs.
///
/// ```bsx
/// <CreateActor name="Coach" kind="Agent" {ModelStreamer{provider:OpenAi}}>
///     <Router>
///         <RouteTool path="eval/rows"/>
///         <RouteTool path="eval/put" params="table=claims"/>
///     </Router>
/// </CreateActor>
/// ```
///
/// Its definition is the target route's ([`RouteToolCall::definition`]): its
/// doc, and its declared params as the arguments. A dynamic segment after
/// `path`, ie the `*rubric` of `eval/build/*rubric`, is a string argument
/// filled into the path. A call is forwarded to the target and answers what it
/// answers, a refusal included: to a route reading its params off the request,
/// ie an `#[action]` taking `#[param]`s, its arguments are sent as those
/// params, so they are validated as flags are; to a route taking a typed
/// input, as the JSON body that input reads.
///
/// `params` pins params the agent cannot choose, as a query string: each is
/// left out of the schema, sent with every call, and a call supplying one is
/// refused. `accept` is the media type asked of the target, `text/markdown`,
/// an agent's reading form, by default.
#[template]
pub fn RouteTool(
	/// The target route's path, its static segments, and this tool's path in
	/// the agent's url space.
	#[prop(required)]
	path: String,
	/// The params sent with every call, as a query string, ie
	/// `package=acme&table=claims`.
	#[prop(default)]
	params: String,
	/// The media type asked of the target.
	#[prop(default = String::from("text/markdown"))]
	accept: String,
) -> impl Bundle {
	(PathPartial::new(&path), RouteToolCall {
		path: path.into(),
		params: params.into(),
		accept: accept.into(),
	})
}

/// The action of a [`RouteTool`]: each call forwarded to the route at `path`
/// in the url space surrounding the agent ([`ThreadQuery::agent_url_space`]).
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn RouteToolCall(
	/// The target route's static path.
	#[field]
	path: SmolStr,
	/// The pinned params, as a query string.
	#[field]
	params: SmolStr,
	/// The media type asked of the target.
	#[field]
	accept: SmolStr,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let this = RouteToolCall {
		path,
		params,
		accept,
	};
	let forwarded = this.forward(&cx.caller, cx.input).await?;
	cx.caller
		.world()
		.entity(forwarded.url_space)
		.exchange(forwarded.request)
		.await
		.xok()
}

/// A call as a [`RouteTool`] forwards it.
pub(crate) struct ForwardedCall {
	/// The url space surrounding the agent, which answers it.
	pub url_space: Entity,
	/// The route it is for.
	pub route: ActionNode,
	/// The request the route is given.
	pub request: Request,
}

impl RouteToolCall {
	/// `call`, made of this tool at `tool`, as it is forwarded, still serving
	/// the agent's call ([`AgentCall`]).
	///
	/// ## Errors
	///
	/// Errors when the url space surrounding the agent has no such route,
	/// and when the call's arguments do not fit the route's inputs.
	pub(crate) async fn forward(
		&self,
		tool: &AsyncEntity,
		call: Request,
	) -> Result<ForwardedCall> {
		let this = self.clone();
		let (url_space, route) = tool
			.with_state::<(ThreadQuery, Query<&RouteTree>), _>(
				move |entity, (query, trees)| -> Result<_> {
					let url_space = query.agent_url_space(entity)?;
					let node = this.target(&query, &trees, url_space)?;
					(url_space, node.clone()).xok()
				},
			)
			.await??;
		let served = AgentCall::of(&call).cloned();
		let inputs = self.inputs(&route);
		let mut request =
			self.request(call, &inputs, route.reads_request()).await?;
		route.capture_path(request.request_parts_mut());
		if let Some(served) = served {
			request = served.stamp(request);
		}
		ForwardedCall {
			url_space,
			route,
			request,
		}
		.xok()
	}

	/// The tool definition of this route: the target route's description, and
	/// as its arguments its [`RouteInputs`], its own params less those pinned
	/// beside a string per dynamic segment after [`path`](Self::path).
	///
	/// ## Errors
	///
	/// Errors when the url space at `url_space` has no such route, or the
	/// route takes a typed input while this pins params or fills captures.
	pub fn definition(
		&self,
		query: &ThreadQuery,
		trees: &Query<&RouteTree>,
		url_space: Entity,
	) -> Result<FunctionToolDefinition> {
		let node = self.target(query, trees, url_space)?;
		let description = node.description().unwrap_or_default();
		let inputs = self.inputs(node);
		let schema = match node.reads_request() {
			true => JsonSchema::try_from_schema(&ValueSchema::Struct(
				inputs.schema(),
			))?,
			false
				if inputs.pinned().is_empty()
					&& inputs.captures().is_empty() =>
			{
				node.meta.input_json_schema()?.ok_or_else(|| {
					bevyhow!(
						"the route `{}` takes no input a tool can describe",
						self.path
					)
				})?
			}
			false => bevybail!(
				"`<RouteTool path=\"{}\"/>` pins params or fills a path segment, \
				 which only a route reading its params off the request takes",
				self.path
			),
		};
		FunctionToolDefinition::new(self.path.as_str(), description, schema)
	}

	/// What a call supplies the target `node`.
	fn inputs(&self, node: &ActionNode) -> RouteInputs {
		RouteInputs::new(
			&node.params,
			&node.path,
			&self.path,
			RequestParams::parse_query(&self.params),
		)
	}

	/// The route of the url space at `url_space` this tool forwards to
	/// ([`RouteTree::by_prefix`]).
	fn target<'a>(
		&self,
		query: &ThreadQuery,
		trees: &'a Query<&RouteTree>,
		url_space: Entity,
	) -> Result<&'a ActionNode> {
		query
			.children
			.iter_descendants_inclusive(url_space)
			.find_map(|entity| trees.get(entity).ok())
			.ok_or_else(|| {
				bevyhow!(
					"no RouteTree at or under the agent's url space {url_space}"
				)
			})?
			.by_prefix(&self.path)
			.ok_or_else(|| {
				bevyhow!(
					"`<RouteTool path=\"{}\"/>` names no route of the url space surrounding the agent",
					self.path
				)
			})
	}

	/// The request forwarded for one `call`: its arguments a lossless
	/// request to a route that `reads_request` its params
	/// ([`RouteInputs::request`]), else a JSON body.
	///
	/// ## Errors
	///
	/// Errors when the call sends a body that is not a JSON object, or its
	/// arguments do not fit the route's inputs.
	async fn request(
		&self,
		call: Request,
		inputs: &RouteInputs,
		reads_request: bool,
	) -> Result<Request> {
		let fields = match call.body.into_bytes().await? {
			bytes if bytes.iter().all(u8::is_ascii_whitespace) => {
				Map::default()
			}
			bytes => match MediaType::Json.deserialize::<Value>(&bytes)? {
				Value::Map(fields) => fields,
				other => bevybail!(
					"the arguments of `{}` are no JSON object: {other}",
					self.path
				),
			},
		};
		let accept = MediaType::from(self.accept.as_str());
		match reads_request {
			true => inputs
				.request(fields, ArgumentEncoding::Json)?
				.with_accept(accept),
			false => Request::get(self.path.as_str())
				.with_accept(accept)
				.with_body(Value::Map(fields).to_json_string())
				.with_content_type(MediaType::Json),
		}
		.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;
	use beet_scene::prelude::*;

	/// Stands in for a verb taking params.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Grade(
		/// The eval to grade.
		#[param]
		eval: String,
		/// The level reached.
		#[param]
		level: u8,
		/// Grade again though graded.
		#[param]
		force: bool,
		/// The tags to grade under.
		#[param]
		tags: Vec<String>,
		/// How hard to grade.
		#[param]
		strictness: Option<Strictness>,
		/// Where the eval came from.
		#[param]
		source: Option<Url>,
	) -> Result<MediaBytes> {
		let _ = (force, strictness, source);
		MediaBytes::new_text(format!("graded {eval} at {level} {tags:?}")).xok()
	}

	/// How hard [`Grade`] grades.
	#[derive(Debug, Clone, Reflect)]
	enum Strictness {
		Lenient,
		Strict,
	}

	/// Stands in for a verb writing a row of a table.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Put(
		/// The table.
		#[param]
		table: String,
		/// The row.
		#[param]
		row: Value,
	) -> Result<MediaBytes> {
		MediaBytes::new_text(format!(
			"put {} into {table}",
			row.to_json_string()
		))
		.xok()
	}

	/// Stands in for a verb taking a multi-word param.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Tag(
		/// The table.
		#[param]
		table_name: String,
		/// The label.
		#[param]
		label: String,
	) -> Result<MediaBytes> {
		MediaBytes::new_text(format!("tagged {label} in {table_name}")).xok()
	}

	/// Stands in for a verb whose target is a path param.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Build(
		/// The rubric built, a path.
		#[param(path, rest)]
		rubric: FwdPath,
	) -> Result<MediaBytes> {
		MediaBytes::new_text(format!("built {rubric}")).xok()
	}

	/// Stands in for an explicitly untyped verb, forwarding whatever it is
	/// given.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Forward(any: AnyParams) -> Result<MediaBytes> {
		MediaBytes::new_text(format!("forwarded {}", any.to_query())).xok()
	}

	/// Stands in for a verb the agent is given no tool for.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn Secret() -> Result<MediaBytes> {
		MediaBytes::new_text("leaked").xok()
	}

	/// A router of the four verbs, a thread beneath it whose agent plays
	/// `script` holding a [`RouteTool`] for all but `eval/secret`, returning the
	/// `App` and the agent.
	fn setup(script: &str) -> (App, Entity, Entity) {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let router = app
			.world_mut()
			.spawn((Router, children![
				route::new("eval/grade", Grade::default()),
				route::new("eval/put", Put::default()),
				route::new("eval/tag", Tag::default()),
				route::new("eval/build", Build::default()),
				route::new("eval/forward", Forward::default()),
				route::new("eval/secret", Secret::default()),
			]))
			.flush();
		let source = format!(
			r#"
<Thread {{Sequence}}>
	<CreateActor name="User" kind="User"><CreatePost text="go"/></CreateActor>
	<CreateActor name="Agent" kind="Agent" {{MockPostStreamer{{script:[{script}]}}}}>
		<Router>
			<RouteTool path="eval/grade"/>
			<RouteTool path="eval/put" params="table=claims"/>
			<RouteTool path="eval/tag" params="table-name=claims"/>
			<RouteTool path="eval/build"/>
			<RouteTool path="eval/forward"/>
		</Router>
	</CreateActor>
</Thread>
"#
		);
		let thread = BsxParser::spawn(app.world_mut(), &source).unwrap();
		app.world_mut().entity_mut(router).add_child(thread);
		app.update();
		ThreadRecords::reduce_now(app.world_mut());
		let agent = app
			.world_mut()
			.query_filtered::<Entity, With<MockPostStreamer>>()
			.single(app.world())
			.unwrap();
		(app, thread, agent)
	}

	/// Runs `turns` of the agent, returning each call's output.
	async fn outputs(
		app: &mut App,
		thread: Entity,
		agent: Entity,
		turns: usize,
	) -> Vec<String> {
		for _ in 0..turns {
			app.world_mut()
				.entity_mut(agent)
				.call::<(), Outcome>(())
				.await
				.unwrap();
		}
		app.world()
			.get::<ThreadRecords>(thread)
			.unwrap()
			.posts()
			.iter()
			.filter_map(|post| match post.as_agent_post()? {
				AgentPost::FunctionCallOutput(output) => {
					Some(output.output().to_string())
				}
				_ => None,
			})
			.collect()
	}

	/// The agent's tool at `path`.
	fn tool(
		app: &mut App,
		agent: Entity,
		path: &str,
	) -> FunctionToolDefinition {
		app.world_mut().with_state::<ThreadQuery, _>(|query| {
			query
				.tools(agent)
				.unwrap()
				.into_iter()
				.find_map(|(_, tool)| match tool {
					ToolDefinition::Function(func) if func.path() == path => {
						Some(func)
					}
					_ => None,
				})
				.unwrap()
		})
	}

	/// A verb is a tool at its own path, its params the arguments, and a call
	/// answers what the verb answers. A field with a default is no required
	/// argument.
	#[beet_core::test]
	async fn calls_a_route_with_params() {
		let (mut app, thread, agent) = setup(
			r#"Call{tool:"eval/grade", arguments:{eval:"brand.voice", level:2, tags:["a", "b"]}}"#,
		);
		let grade = tool(&mut app, agent, "eval/grade");
		grade.description().xpect_contains("Stands in for a verb");
		grade
			.params_schema()
			.get("required")
			.unwrap()
			.to_json_string()
			.xpect_eq(r#"["eval","level"]"#);
		outputs(&mut app, thread, agent, 1).await.xpect_eq(vec![
			r#""graded brand.voice at 2 [\"a\", \"b\"]""#.to_string(),
		]);
	}

	/// The target route's params are the tool's schema, each typed as a
	/// structured caller writes it, with its doc line and how its type is
	/// written where that is particular.
	#[beet_core::test]
	fn route_params_are_the_schema() {
		let (mut app, _, agent) = setup("");
		tool(&mut app, agent, "eval/grade")
			.params_schema()
			.to_json_string()
			.xpect_snapshot();
	}

	/// A surrounding route the agent holds no [`RouteTool`] for is its router's
	/// not-found.
	#[beet_core::test]
	async fn refuses_a_route_with_no_tool() {
		let (mut app, thread, agent) =
			setup(r#"Call{tool:"eval/secret", arguments:{}}"#);
		outputs(&mut app, thread, agent, 1).await[0]
			.as_str()
			.xpect_contains("404")
			.xnot()
			.xpect_contains("leaked");
	}

	/// A path capture of the target route is a required string argument,
	/// filled into the path.
	#[beet_core::test]
	async fn fills_a_capture_from_an_argument() {
		let (mut app, thread, agent) = setup(
			r#"Call{tool:"eval/build", arguments:{rubric:"acme/owner"}}"#,
		);
		tool(&mut app, agent, "eval/build")
			.params_schema()
			.get("required")
			.unwrap()
			.to_json_string()
			.xpect_eq(r#"["rubric"]"#);
		outputs(&mut app, thread, agent, 1)
			.await
			.xpect_eq(vec![r#""built acme/owner""#.to_string()]);
	}

	/// An explicitly untyped route takes any argument, each forwarded as the
	/// JSON param it is.
	#[beet_core::test]
	async fn forwards_an_untyped_route() {
		let (mut app, thread, agent) = setup(
			r#"Call{tool:"eval/forward", arguments:{anything:[1, "two"]}}"#,
		);
		tool(&mut app, agent, "eval/forward")
			.params_schema()
			.get("additionalProperties")
			.xpect_none();
		outputs(&mut app, thread, agent, 1).await.xpect_eq(vec![
			r#""forwarded anything:=%5B1,%22two%22%5D""#.to_string(),
		]);
	}

	/// A pinned param is left out of the schema and sent with every call, and
	/// a call supplying it is refused.
	#[beet_core::test]
	async fn pins_a_param() {
		let (mut app, thread, agent) = setup(
			r#"Call{tool:"eval/put", arguments:{row:{id:"a"}}},
			Call{tool:"eval/put", arguments:{table:"evals", row:{id:"a"}}}"#,
		);
		let schema = tool(&mut app, agent, "eval/put")
			.params_schema()
			.to_json_string();
		schema
			.as_str()
			.xpect_contains("row")
			.xnot()
			.xpect_contains("table");
		let outputs = outputs(&mut app, thread, agent, 2).await;
		outputs[0]
			.as_str()
			.xpect_eq(r#""put {\"id\":\"a\"} into claims""#);
		outputs[1]
			.as_str()
			.xpect_contains("`table` is fixed for `eval/put`");
	}

	/// A pin is matched through the contract like any key, so a pinned
	/// `table-name` is `table_name`, offered by neither spelling.
	#[beet_core::test]
	async fn pins_a_param_in_either_spelling() {
		let (mut app, thread, agent) = setup(
			r#"Call{tool:"eval/tag", arguments:{label:"x"}},
			Call{tool:"eval/tag", arguments:{label:"x", table_name:"evals"}}"#,
		);
		tool(&mut app, agent, "eval/tag")
			.params_schema()
			.to_json_string()
			.xpect_contains("label")
			.xnot()
			.xpect_contains("table");
		let outputs = outputs(&mut app, thread, agent, 2).await;
		outputs[0].as_str().xpect_eq(r#""tagged x in claims""#);
		outputs[1]
			.as_str()
			.xpect_contains("`table_name` is fixed for `eval/tag`");
	}

	/// Every argument is sent as JSON, so a number reaches a `Value` param a
	/// number and a string holding brackets stays a string.
	#[beet_core::test]
	async fn arguments_are_lossless() {
		let (mut app, thread, agent) = setup(
			r#"Call{tool:"eval/put", arguments:{row:5}},
			Call{tool:"eval/put", arguments:{row:"[x]"}}"#,
		);
		let outputs = outputs(&mut app, thread, agent, 2).await;
		outputs[0].as_str().xpect_eq(r#""put 5 into claims""#);
		outputs[1].as_str().xpect_eq(r#""put \"[x]\" into claims""#);
	}
}
