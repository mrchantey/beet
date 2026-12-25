//! A network of a street's neighbors, as a page, a picture and a list.
use crate::prelude::*;
use beet_net::prelude::*;
use beet_ui::style::material::MaterialStylePlugin;

/// Someone living on a street.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
struct Neighbor {
	name: SmolStr,
	street: SmolStr,
	trade: SmolStr,
}

/// Knows another neighbor.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = KnownBy)]
struct Knows(Entity);

/// Who knows this one.
#[derive(Debug, Component)]
#[relationship_target(relationship = Knows)]
struct KnownBy(Vec<Entity>);

/// What is held of one link.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
struct Tie {
	kind: Option<SmolStr>,
	status: Option<Certainty>,
	source: SmolStr,
}

/// How a link is known.
#[derive(Debug, Clone, Copy, Reflect)]
enum Certainty {
	Seen,
	SaidByOne,
}

/// A world drawing networks for a page.
fn world() -> World {
	with_types(
		(
			MinimalPlugins,
			MaterialStylePlugin::default(),
			RecordPlugin,
			VectorPlugin,
		)
			.into_world(),
	)
}

/// `world` knowing neighbors.
fn with_types(world: World) -> World {
	{
		let mut types = world.resource::<AppTypeRegistry>().write();
		types.register::<Neighbor>();
		types.register::<Knows>();
		types.register::<Tie>();
	}
	world
}

/// The view every test draws, over `street`s of [`Neighbor`]s.
fn view() -> NetworkView {
	let field = |text: &str| Some(ComponentField::parse(text).unwrap());
	NetworkView {
		title: "Who knows whom".into(),
		nodes: vec!["Neighbor".into()],
		links: vec!["Knows".into()],
		label: field("Neighbor.name"),
		group: field("Neighbor.street").into_iter().collect(),
		kind: field("Tie.kind"),
		certainty: field("Tie.status"),
		certain: vec!["seen".into(), "said by one".into()],
		detail: field("Tie.source").into_iter().collect(),
		..default()
	}
}

/// A page holding `names`, each on the street after its colon.
fn neighbors(world: &mut World, names: &[&str]) -> (Entity, Vec<Entity>) {
	let page = world.spawn(Element::new("main")).id();
	let neighbors = names
		.iter()
		.map(|name| {
			let (name, street) = name.split_once(':').unwrap_or((name, ""));
			world
				.spawn((
					Neighbor {
						name: name.into(),
						street: street.into(),
						..default()
					},
					ChildOf(page),
				))
				.id()
		})
		.collect();
	(page, neighbors)
}

/// A link of its own, a child of `from` holding what is known of it.
fn tie(
	world: &mut World,
	from: Entity,
	to: Entity,
	kind: &str,
	status: Option<Certainty>,
) {
	world.spawn((
		Knows(to),
		Tie {
			kind: Some(kind.into()),
			status,
			source: "https://example.com/minutes".into(),
		},
		ChildOf(from),
	));
}

/// The page `root` with `view` drawn on it.
fn draw(world: &mut World, root: Entity, view: NetworkView) -> String {
	let entity = world
		.query_filtered::<Entity, With<NetworkView>>()
		.iter(world)
		.next();
	match entity {
		Some(entity) => world.entity_mut(entity).insert(view).id(),
		None => world.spawn((view, ChildOf(root))).id(),
	};
	html(world, root)
}

/// `page` as the instance of a document taking a view, built for `query`.
fn ask(world: &mut World, page: Entity, query: &str) {
	let schema = ValueSchema::Struct(StructSchema {
		fields: vec![NamedFieldSchema::new(
			"view",
			ValueSchema::of::<NetworkState>(),
		)],
		..default()
	});
	let mut props = RequestProps::default();
	props.set_request(Some(PropsRequest {
		params: RequestParams::parse_query(query),
		..default()
	}));
	let base = value!({
		"view": Value::from_serde(NetworkState::default()).unwrap()
	});
	let binding = props
		.binding(default(), &schema, base.clone())
		.unwrap()
		.unwrap();
	world.entity_mut(page).insert((binding, Props(base)));
}

/// The page `root` as it is served.
fn html(world: &mut World, root: Entity) -> String {
	RecordSync::settle(world);
	HtmlRenderer::new()
		.render(&mut RenderContext::new(
			world,
			root,
			&RequestParts::default(),
		))
		.unwrap()
		.to_string()
}

/// The sentences of the list in `html`, its tags removed.
fn list(html: &str) -> String {
	let list = html.split("<summary>").nth(1).expect("a list");
	let mut text = String::new();
	let mut in_tag = false;
	for char in list.chars() {
		match char {
			'<' => in_tag = true,
			'>' => {
				in_tag = false;
				text.push(' ');
			}
			char if !in_tag => text.push(char),
			_ => {}
		}
	}
	text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Three neighbors: Ada knows Bo twice over, once by each spelling of a
/// link, Bo knows Ada, and Cy knows no one.
fn three(world: &mut World) -> Entity {
	let (page, people) = neighbors(world, &["Bo", "Ada", "Cy"]);
	let [bo, ada, _] = people.as_slice() else {
		unreachable!()
	};
	world.entity_mut(*ada).insert(Knows(*bo));
	tie(world, *ada, *bo, "LentTo", Some(Certainty::SaidByOne));
	tie(world, *bo, *ada, "knows", Some(Certainty::Seen));
	page
}

/// A relationship on a node and one on a child of it holding what is known
/// of the link each read as one edge of the node, both of a pair are drawn,
/// and a node with no link is still there.
#[beet_core::test]
fn reads_every_link_as_an_edge() {
	let mut world = world();
	let page = three(&mut world);
	let html = draw(&mut world, page, view());
	html.as_str()
		.xpect_contains("Who knows whom")
		.xpect_contains("3 nodes and 3 links.")
		// each kind by its word and class, each certainty by its line
		.xpect_contains(">lent to</text>")
		.xpect_contains("kind-lent-to")
		.xpect_contains("certainty-said-by-one")
		.xpect_contains("network-dash-0")
		.xpect_contains("network-dash-1")
		.xpect_contains("network-dash-unknown");
	list(&html).xpect_eq(
		"The same as a list \
		 Ada knows Bo, certainty unknown lent to Bo, said by one \
		 Bo knows Ada, seen \
		 Bo Ada knows Bo, certainty unknown Ada lent to Bo, said by one \
		 knows Ada, seen \
		 Cy, no links",
	);
	// three lines apart, though all are between one pair
	let lines = html
		.split("<path")
		.filter(|path| path.contains("network-link"))
		.filter_map(|path| path.split(" d=\"").nth(1)?.split('"').next())
		.take(3)
		.collect::<HashSet<_>>();
	lines.len().xpect_eq(3);
}

/// The same network is the same picture, whatever order it spawned in.
#[beet_core::test]
fn draws_the_same_network_the_same() {
	let names = ["Ada:Hill", "Bo:Hill", "Cy:Quay", "Di:Quay", "Eve:Quay"];
	let picture = |order: &[usize]| {
		let mut world = world();
		let spawned =
			order.iter().map(|index| names[*index]).collect::<Vec<_>>();
		let (page, people) = neighbors(&mut world, &spawned);
		let person = |index: usize| {
			people[order.iter().position(|held| *held == index).unwrap()]
		};
		for index in order {
			let next = (index + 1) % names.len();
			tie(&mut world, person(*index), person(next), "knows", None);
		}
		draw(&mut world, page, view())
			.split("<figure")
			.nth(1)
			.unwrap()
			.to_string()
	};
	picture(&[0, 1, 2, 3, 4]).xpect_eq(picture(&[3, 0, 4, 2, 1]));
}

/// Neighbors on two streets, five links among them.
fn streets(world: &mut World) -> Entity {
	let (page, people) =
		neighbors(world, &["Ada:Hill", "Bo:Hill", "Cy:Quay", "Di:Quay", "Eve"]);
	for (from, to) in [(0, 1), (0, 2), (1, 2), (2, 0), (3, 2)] {
		tie(world, people[from], people[to], "knows", None);
	}
	page
}

/// Past its limit a network is drawn by group, every link counted once, on
/// a line between two groups or inside one, and a group opens to its members.
#[beet_core::test]
fn groups_a_dense_network() {
	let mut world = world();
	let page = streets(&mut world);
	let grouped = NetworkView { limit: 4, ..view() };
	let html = draw(&mut world, page, grouped.clone());
	html.as_str()
		.xpect_contains("5 nodes and 5 links.")
		.xpect_contains("Those sharing a street are drawn as one, 2 groups");
	list(&html).xpect_eq(
		"The same as a list \
		 Hill, 2 nodes, 1 link between them \
		 Hill to Quay: 2 knows Cy knows Ada, certainty unknown \
		 Quay, 2 nodes, 1 link between them \
		 Hill to Quay: 2 knows Cy knows Ada, certainty unknown \
		 Eve, no links",
	);
	// one open, its members by name beside the other still closed, and what
	// was selected still selected
	let html = draw(&mut world, page, NetworkView {
		view: NetworkState {
			select: "ada".into(),
			open: vec!["street:hill".into()],
			..default()
		},
		..grouped
	});
	html.as_str()
		.xpect_contains("<strong>Ada</strong>")
		.xpect_contains("network-cluster");
	list(&html)
		.xpect_contains("Ada knows Bo, certainty unknown")
		.xpect_contains("Ada knows Cy, certainty unknown")
		.xpect_contains("Quay, 2 nodes");
}

/// An open group too large to draw by name is drawn by the next field, one of
/// those opens to its members beside the rest, and a node's detail names each
/// group it is in.
#[beet_core::test]
fn groups_what_an_open_group_holds() {
	let mut world = world();
	let page = world.spawn(Element::new("main")).id();
	for (name, street, trade) in [
		("Ada", "Hill", "Baker"),
		("Bo", "Hill", "Baker"),
		("Cy", "Hill", "Smith"),
		("Di", "Hill", "Smith"),
		("Eve", "Quay", "Baker"),
		("Fay", "Quay", "Smith"),
	] {
		world.spawn((
			Neighbor {
				name: name.into(),
				street: street.into(),
				trade: trade.into(),
			},
			ChildOf(page),
		));
	}
	let open = |open: &[&str]| NetworkView {
		group: ["Neighbor.street", "Neighbor.trade"]
			.map(|field| ComponentField::parse(field).unwrap())
			.into(),
		limit: 3,
		view: NetworkState {
			select: "ada".into(),
			open: open.iter().map(|key| (*key).into()).collect(),
			..default()
		},
		..view()
	};
	draw(&mut world, page, open(&[]))
		.xref()
		.xpect_contains("sharing a street or a trade are drawn as one, 2")
		.xpect_contains(" street: Hill trade: Baker");
	let html = draw(&mut world, page, open(&["street:hill"]));
	html.as_str().xpect_contains(">Hill</text>");
	list(&html).xpect_eq(
		"The same as a list \
		 Baker, 2 nodes, no links to another \
		 Smith, 2 nodes, no links to another \
		 Quay, 2 nodes, no links to another",
	);
	let html = draw(
		&mut world,
		page,
		open(&["street:hill", "street:hill/trade:smith"]),
	);
	html.as_str()
		.xpect_contains(">Hill</text>")
		.xpect_contains(">Hill, Smith</text>");
	list(&html)
		.xpect_contains("Baker, 2 nodes")
		.xpect_contains("Cy, no links")
		.xpect_contains("Quay, 2 nodes");
	// what is small enough is drawn by name at once
	list(&draw(&mut world, page, open(&["street:quay"])))
		.xpect_contains("Eve, no links")
		.xpect_contains("Hill, 4 nodes");
}

/// One node alone with its neighbors.
#[beet_core::test]
fn shows_a_nodes_neighbors() {
	let mut world = world();
	let page = streets(&mut world);
	let html = draw(&mut world, page, NetworkView {
		view: NetworkState::default().around("di"),
		..view()
	});
	html.as_str()
		.xpect_contains("Only Di and its neighbors are shown.");
	list(&html)
		.xpect_contains("Cy Di knows Cy")
		.xnot()
		.xpect_contains("Ada");
}

/// What depends on a node is said and marked with it gone, as imagined, and
/// the rest stays where it was.
#[beet_core::test]
fn imagines_a_node_gone() {
	let mut world = world();
	let page = streets(&mut world);
	let without = |key: &str| NetworkView {
		view: NetworkState::default().without(key),
		..view()
	};
	let boxes = |html: &str| {
		html.split("<rect")
			.skip(1)
			.filter_map(|rect| rect.split("transform=\"").nth(1))
			.filter_map(|place| place.split('"').next().map(str::to_string))
			.collect::<Vec<_>>()
	};
	let whole = draw(&mut world, page, view());
	let html = draw(&mut world, page, without("cy"));
	html.as_str()
		.xpect_contains(
			"What if Cy were gone, with its 4 links? By the links held here, \
			 1 node is cut off from the other 2: Di. This is imagined, not a \
			 fact.",
		)
		.xpect_contains(">imagined gone</text>")
		.xpect_contains(">cut off</text>");
	boxes(&html).xpect_eq(boxes(&whole));
	list(&html)
		.xpect_contains("Cy, imagined gone")
		.xpect_contains("Di, cut off");
	// a node nothing depends on
	draw(&mut world, page, without("ada"))
		.xpect_contains("everything it was linked to stays connected");
}

/// A link with an end out of reach is counted, and one wholly on another
/// page is no part of this one.
#[beet_core::test]
fn counts_a_link_leading_nowhere() {
	let mut world = world();
	let (page, people) = neighbors(&mut world, &["Ada"]);
	let (_, others) = neighbors(&mut world, &["Bo", "Cy"]);
	tie(&mut world, people[0], others[0], "knows", None);
	tie(&mut world, others[0], others[1], "knows", None);
	draw(&mut world, page, view())
		.xpect_contains(
			"1 node and 0 links. 1 link more with an end that is not here.",
		)
		.xnot()
		.xpect_contains("Cy");
}

/// A terminal draws no picture, so it shows the list.
#[beet_core::test]
fn reads_as_a_list_in_a_terminal() {
	let mut world = with_types((CharcellPlugin, VectorPlugin).into_world());
	let page = three(&mut world);
	draw(&mut world, page, view());
	let text = CharcellRenderer
		.render(&mut RenderContext::new(
			&mut world,
			page,
			&RequestParts::get("/").with_accept(MediaType::Charcell),
		))
		.unwrap()
		.to_string();
	text.as_str()
		.xpect_contains("Who knows whom 3 nodes and 3 links.")
		.xpect_contains("lent to Bo, said by one")
		.xpect_contains("Cy, no links")
		.xnot()
		.xpect_contains("network");
	// none of the picture's words are read as prose above it
	text.lines()
		.filter(|line| line.trim() == "lent to")
		.count()
		.xpect_eq(0);
}

/// A network is a picture by itself, its lines, tones and words written into
/// it rather than left to a page's stylesheet.
#[cfg(feature = "animated_svg")]
#[beet_core::test]
fn is_a_picture() {
	let mut world = world();
	let page = three(&mut world);
	draw(&mut world, page, view());
	DocRenderers::render(
		&mut world,
		page,
		&RequestParts::get("/").with_accept(MediaType::Svg),
	)
	.unwrap()
	.to_string()
	.xpect_contains(">lent to</text>")
	.xpect_contains("stroke-dasharray=")
	.xpect_contains("text-anchor=\"middle\"")
	.xnot()
	.xpect_contains("The same as a list");
}

/// Every choice is a link holding the whole address, the page's other
/// params with it, and a link and its evidence open together.
#[beet_core::test]
fn links_to_each_view_of_itself() {
	let mut world = world();
	let page = three(&mut world);
	ask(&mut world, page, "lang=en&view.select=bo&view.open=x");
	draw(&mut world, page, NetworkView {
		view: NetworkState::default().selecting("ada~lent-to~bo"),
		..view()
	})
	.xref()
	.xpect_contains(r#"id="figure-view""#)
	.xpect_contains(r##"href="?lang=en&amp;view.select=ada#figure-view""##)
	.xpect_contains("<strong>Ada lent to Bo, said by one</strong>")
	.xpect_contains(r#"<a href="https://example.com/minutes">"#)
	// the picture is no second stop for a keyboard or a reader
	.xpect_contains(r#"aria-hidden="true""#)
	.xpect_contains(r#"tabindex="-1""#);
}

/// What a link rests on is as likely a page of its own site.
#[beet_core::test]
fn links_to_a_page_of_its_own_site() {
	let mut world = world();
	let page = neighbors(&mut world, &["Ada:Hill"]).0;
	world.spawn((
		Neighbor {
			name: "Bo".into(),
			trade: "/neighbors/bo".into(),
			..default()
		},
		ChildOf(page),
	));
	draw(&mut world, page, NetworkView {
		view: NetworkState::default().selecting("bo"),
		detail: vec![ComponentField::parse("Neighbor.trade").unwrap()],
		..view()
	})
	.xpect_contains(r#"<a href="/neighbors/bo">"#);
}

/// A view follows what it reads: a node come, a field changed and a link
/// gone, and is still while nothing changes.
#[beet_core::test]
fn follows_what_it_reads() {
	let mut world = world();
	let (page, people) = neighbors(&mut world, &["Ada", "Bo"]);
	tie(&mut world, people[0], people[1], "knows", None);
	draw(&mut world, page, view()).xpect_contains("Ada knows Bo");
	let picture = |world: &mut World| {
		world
			.query_filtered::<Entity, With<ShapeView>>()
			.single(world)
			.unwrap()
	};
	let drawn = picture(&mut world);
	html(&mut world, page);
	picture(&mut world).xpect_eq(drawn);
	world.get_mut::<Neighbor>(people[1]).unwrap().name = "Bea".into();
	html(&mut world, page).xpect_contains("Ada knows Bea");
	let link = world
		.query_filtered::<Entity, With<Knows>>()
		.single(&world)
		.unwrap();
	world.entity_mut(link).despawn();
	html(&mut world, page).xpect_contains("2 nodes and 0 links.");
	// a page given its address after it was drawn
	ask(&mut world, page, "");
	html(&mut world, page)
		.xpect_contains(r##"href="?view.select=ada#figure-view""##);
}

/// A document declares a network and takes its view as a prop, the whole
/// of it authored as text.
#[beet_core::test]
fn is_authored_as_markup() {
	let mut world = world();
	let page = three(&mut world);
	let body = BsxParser::body(
		&world,
		r#"<NetworkView title="Friends" nodes=["Neighbor"] links=["Knows"]
			label="Neighbor.name" kind="Tie.kind" certainty="Tie.status"
			certain=["seen"] detail=["Tie.source"] limit=12
			view={select:"cy"}/>"#,
	)
	.unwrap();
	let entity = world.spawn(ChildOf(page)).id();
	world.entity_mut(entity).insert_template(body).unwrap();
	html(&mut world, page)
		.xpect_contains("Friends")
		.xpect_contains("<strong>Cy</strong>");
}

/// A network too large to name is read, grouped and drawn within a time a
/// page can wait, and `cargo test -- --log-cases` says what it was.
#[beet_core::test]
fn draws_five_thousand_links() {
	let (nodes, links) = (1000, 5000);
	let mut world = world();
	let names = (0..nodes)
		.map(|index| format!("Neighbor {index}:Street {}", index % 24))
		.collect::<Vec<_>>();
	let names = names.iter().map(String::as_str).collect::<Vec<_>>();
	let (page, people) = neighbors(&mut world, &names);
	for index in 0..links {
		let from = people[index * 7 % nodes];
		let to = people[(index * 13 + index / nodes + 1) % nodes];
		tie(&mut world, from, to, "knows", None);
	}
	let started = Instant::now();
	let html = draw(&mut world, page, view());
	let took = started.elapsed();
	info!("{nodes} nodes and {links} links drawn in {took:?}");
	html.xpect_contains(&format!("{nodes} nodes and {links} links."));
	(took.as_secs() < 20).xpect_true();
}
