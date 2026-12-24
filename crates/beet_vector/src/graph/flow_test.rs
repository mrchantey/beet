//! A dam's water, a library's queue and a hall's repairs, each as a figure
//! and as text.
use crate::prelude::*;
use beet_net::prelude::*;
use beet_ui::style::material::MaterialStylePlugin;

/// Somewhere water is held.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
struct Store {
	name: SmolStr,
	opening: Option<f32>,
	closing: Option<f32>,
	unit: SmolStr,
}

/// Water moving over a year.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
struct Release {
	name: SmolStr,
	amount: SmolStr,
	unit: SmolStr,
	year: SmolStr,
}

/// The store a release leaves.
#[derive(Debug, Component, Reflect)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = Drains)]
struct DrawnFrom(Entity);

/// The releases leaving a store.
#[derive(Debug, Component)]
#[relationship_target(relationship = DrawnFrom)]
struct Drains(Vec<Entity>);

/// The store a release fills.
#[derive(Debug, Component, Reflect)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = FilledBy)]
struct FilledInto(Entity);

/// The releases filling a store.
#[derive(Debug, Component)]
#[relationship_target(relationship = FilledInto)]
struct FilledBy(Vec<Entity>);

/// Moves another factor, or a decision.
#[derive(Debug, Component, Reflect)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = MovedBy)]
struct Moves(Entity);

/// What moves this.
#[derive(Debug, Component)]
#[relationship_target(relationship = Moves)]
struct MovedBy(Vec<Entity>);

/// What is held of one [`Moves`].
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
struct Effect {
	sign: SmolStr,
	delay: SmolStr,
	account: SmolStr,
	basis: SmolStr,
}

/// Something that rises and falls.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
struct Factor;

/// Someone who may move a decision.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
struct Person;

/// Something to be decided.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
struct Choice;

/// A world drawing figures for a page.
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

/// `world` knowing every type here.
fn with_types(world: World) -> World {
	{
		let mut types = world.resource::<AppTypeRegistry>().write();
		types.register::<Store>();
		types.register::<Release>();
		types.register::<DrawnFrom>();
		types.register::<FilledInto>();
		types.register::<Moves>();
		types.register::<Effect>();
		types.register::<Factor>();
		types.register::<Person>();
		types.register::<Choice>();
	}
	world
}

fn field(text: &str) -> ComponentField { ComponentField::parse(text).unwrap() }

/// The page `root` with `figure` drawn on it, as it is served.
fn draw(world: &mut World, root: Entity, figure: impl Bundle) -> String {
	world.spawn((figure, ChildOf(root)));
	served(world, root)
}

/// The page `root` as it is served.
fn served(world: &mut World, root: Entity) -> String {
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

/// The text of `html`, its tags removed.
fn text(html: &str) -> String {
	let mut text = String::new();
	let mut in_tag = false;
	for char in html.chars() {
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

/// A year of a dam that opened at 40, 12 raining in, 8 released and
/// `evaporated` lost, reported to close at `closing`.
fn dam(
	world: &mut World,
	evaporated: &str,
	closing: Option<f32>,
) -> (Entity, Entity) {
	let page = world.spawn(Element::new("main")).id();
	let dam = world
		.spawn((ChildOf(page), Store {
			name: "The dam".into(),
			opening: Some(40.),
			closing,
			unit: "ML".into(),
		}))
		.id();
	let release = |name: &str, amount: &str| Release {
		name: name.into(),
		amount: amount.into(),
		year: "2024".into(),
		..default()
	};
	world.spawn((ChildOf(page), release("Rain", "12"), FilledInto(dam)));
	world.spawn((ChildOf(page), release("Supply", "8"), DrawnFrom(dam)));
	world.spawn((
		ChildOf(page),
		release("Evaporation", evaporated),
		DrawnFrom(dam),
	));
	(page, dam)
}

/// The view every test draws a dam by.
fn stock_flow() -> StockFlowView {
	StockFlowView {
		title: "The dam's year".into(),
		stocks: vec!["Store".into()],
		flows: vec!["Release".into()],
		from: Some("DrawnFrom".into()),
		to: Some("FilledInto".into()),
		label: vec![field("Store.name"), field("Release.name")],
		opening: Some(field("Store.opening")),
		closing: Some(field("Store.closing")),
		amount: Some(field("Release.amount")),
		unit: vec![field("Store.unit"), field("Release.unit")],
		period: vec![field("Release.year")],
		during: "2024".into(),
		..default()
	}
}

/// What is left is worked out, and agrees with what was reported.
#[beet_core::test]
fn a_stock_closes_at_what_is_left() {
	let mut world = world();
	let (page, _) = dam(&mut world, "2", Some(42.));
	let html = draw(&mut world, page, stock_flow());
	html.as_str()
		.xpect_contains("closes at 42 ML")
		.xpect_contains("network-pipe")
		.xpect_contains("network-cloud")
		.xnot()
		.xpect_contains("network-unexplained");
	text(&html)
		.xpect_contains("2024. 1 stock and 3 flows.")
		.xpect_contains(
			"The dam opened at 40 ML, 12 ML in and 10 ML out, so it closes at \
			 42 ML, as reported.",
		)
		.xpect_contains("Rain into The dam from outside, 12 ML")
		.xpect_contains("Supply out of The dam to outside, 8 ML");
}

/// A difference is said to be unexplained, and is no flow.
#[beet_core::test]
fn a_difference_stays_unexplained() {
	let mut world = world();
	let (page, _) = dam(&mut world, "2", Some(45.));
	let html = draw(&mut world, page, stock_flow());
	html.as_str()
		.xpect_contains(">3 ML unexplained</text>")
		.xpect_contains("network-unexplained");
	text(&html).xpect_contains("3 flows").xpect_contains(
		"so it closes at 42 ML. It was reported at 45 ML, leaving 3 ML \
		 unexplained.",
	);
}

/// Tenths held as an `f32` are read as they were written, leaving nothing
/// unexplained.
#[beet_core::test]
fn reads_a_number_as_it_was_written() {
	let mut world = world();
	let page = world.spawn(Element::new("main")).id();
	let cup = world
		.spawn((ChildOf(page), Store {
			name: "The cup".into(),
			opening: Some(0.1),
			closing: Some(0.3),
			unit: "L".into(),
		}))
		.id();
	world.spawn((ChildOf(page), FilledInto(cup), Release {
		name: "Tap".into(),
		amount: "0.2".into(),
		year: "2024".into(),
		..default()
	}));
	text(&draw(&mut world, page, stock_flow())).xpect_contains(
		"The cup opened at 0.1 L, 0.2 L in and 0 L out, so it closes at \
		 0.3 L, as reported.",
	);
}

/// A flow nobody measured closes nothing, is no zero, and what is written in
/// place of a number is still read out.
#[beet_core::test]
fn an_unknown_flow_leaves_a_balance_incomplete() {
	let mut world = world();
	let (page, _) = dam(&mut world, "a fair bit", Some(42.));
	let html = draw(&mut world, page, stock_flow());
	html.as_str()
		.xpect_contains(">incomplete</text>")
		.xpect_contains("network-dash-unknown")
		.xpect_contains("unknown (a fair bit)")
		.xnot()
		.xpect_contains("closes at");
	text(&html)
		.xpect_contains("1 balance is incomplete.")
		.xpect_contains(
			"The dam is incomplete, not knowing how much Evaporation moved. \
			 What is known comes to 44 ML and 42 ML was reported. \
			 The difference of -2 ML is what is missing",
		);
}

/// Another unit is never added up, another year is left out, and a flow to
/// what is not shown still left the stock.
#[beet_core::test]
fn adds_only_what_belongs() {
	let mut world = world();
	let (page, dam) = dam(&mut world, "2", None);
	world.spawn((ChildOf(page), DrawnFrom(dam), Release {
		name: "Leak".into(),
		amount: "3".into(),
		unit: "GL".into(),
		year: "2024".into(),
	}));
	world.spawn((ChildOf(page), DrawnFrom(dam), Release {
		name: "Flood".into(),
		amount: "30".into(),
		year: "2023".into(),
		..default()
	}));
	let elsewhere = world.spawn((ChildOf(page), Factor)).id();
	world.spawn((
		ChildOf(page),
		DrawnFrom(dam),
		FilledInto(elsewhere),
		Release {
			name: "Pipeline".into(),
			amount: "1".into(),
			year: "2024".into(),
			..default()
		},
	));
	text(&draw(&mut world, page, stock_flow()))
		.xpect_contains("5 flows.")
		.xpect_contains("1 entry is of another period and left out.")
		.xpect_contains("1 flow joins more than what is shown")
		.xpect_contains(
			"not knowing what the 3 GL of Leak is in ML. What is known comes \
			 to 41 ML.",
		)
		.xnot()
		.xpect_contains("Flood");
}

/// A page of [`Factor`]s named `names`, and `links` between them, each its
/// ends, sign, delay and explanation.
fn factors(
	world: &mut World,
	names: &[&str],
	links: &[(usize, usize, &str, &str, &str)],
) -> Entity {
	let page = world.spawn(Element::new("main")).id();
	let factors = names
		.iter()
		.map(|name| {
			world
				.spawn((ChildOf(page), Factor, Name::new(name.to_string())))
				.id()
		})
		.collect::<Vec<_>>();
	for (source, target, sign, delay, account) in links {
		world.spawn((
			ChildOf(factors[*source]),
			Moves(factors[*target]),
			Effect {
				sign: (*sign).into(),
				delay: (*delay).into(),
				account: (*account).into(),
				..default()
			},
		));
	}
	page
}

/// The view every test draws factors by.
fn causal_loop() -> CausalLoopView {
	CausalLoopView {
		title: "Why the queue grows".into(),
		nodes: vec!["Factor".into()],
		links: vec!["Moves".into()],
		sign: Some(field("Effect.sign")),
		delay: Some(field("Effect.delay")),
		explanation: Some(field("Effect.account")),
		..default()
	}
}

/// A loop is named by its signs, and one of them unknown leaves it unnamed,
/// saying which would decide it.
#[beet_core::test]
fn names_a_loop_only_where_every_sign_is_known() {
	let mut world = world();
	let names = ["Queue", "Wait", "Visits", "Staff"];
	let page = factors(&mut world, &names, &[
		(0, 1, "+", "", ""),
		(1, 2, "-", "a month", ""),
		(2, 0, "+", "", ""),
		(0, 3, "+", "true", ""),
		(3, 0, "maybe", "", ""),
	]);
	let html = draw(&mut world, page, causal_loop());
	html.as_str()
		.xpect_contains(">B1</text>")
		.xpect_contains(">−</text>")
		.xpect_contains(">?</text>")
		.xpect_contains(">a month</text>")
		.xpect_contains("network-delay")
		.xnot()
		.xpect_contains(">R1</text>");
	// the sign nobody knows, and no mark for the loop it leaves unnamed
	html.matches(">?</text>").count().xpect_eq(1);
	text(&html)
		.xpect_contains("B1, balancing: Queue → Wait → Visits → Queue")
		.xpect_contains(
			"A loop of unknown kind: Queue → Staff → Queue. Nobody knows \
			 which way Staff moves Queue",
		)
		.xpect_contains("More Wait, less Visits, after a month")
		.xpect_contains("More Queue, more Staff, after a delay")
		.xpect_contains("nobody knows which way (maybe)");
}

/// Two explanations are two pictures of one layout, each with the loops it
/// makes and the links both share.
#[beet_core::test]
fn explanations_sit_side_by_side() {
	let mut world = world();
	let page = factors(&mut world, &["Queue", "Wait", "Staff"], &[
		(0, 1, "+", "", ""),
		(1, 0, "+", "", "Crowding"),
		(1, 2, "+", "", "Rostering"),
		(2, 0, "-", "", "Rostering"),
	]);
	let html = draw(&mut world, page, causal_loop());
	html.matches("<svg").count().xpect_eq(2);
	let (_, sides) = html.split_once("Explanation: Crowding").unwrap();
	let (crowding, rostering) =
		sides.split_once("Explanation: Rostering").unwrap();
	text(crowding)
		.xpect_contains("R1, reinforcing: Queue → Wait → Queue")
		.xnot()
		.xpect_contains("balancing");
	text(rostering)
		.xpect_contains("B1, balancing: Queue → Wait → Staff → Queue")
		.xpect_contains("More Queue, more Wait")
		.xnot()
		.xpect_contains("reinforcing");
	// each box is where it is in the other
	let boxes = |html: &str| {
		html.split("<rect")
			.skip(1)
			.map(|rect| {
				rect.split("transform=\"")
					.nth(1)
					.and_then(|held| held.split('"').next())
					.unwrap_or_default()
					.to_string()
			})
			.collect::<Vec<_>>()
	};
	boxes(crowding).len().xpect_eq(3);
	boxes(crowding).xpect_eq(boxes(rostering));
}

/// Who holds a power formally is told from who is only thought to, a basis
/// nobody says is never taken for formal, and a power nobody holds is still
/// asked after.
#[beet_core::test]
fn formal_powers_are_told_from_perceived() {
	let mut world = world();
	let page = world.spawn(Element::new("main")).id();
	let mut choice = |name: &str| {
		world
			.spawn((ChildOf(page), Choice, Name::new(name.to_string())))
			.id()
	};
	let hall = choice("Repair the hall");
	choice("Paint the fence");
	for (name, kind, basis) in [
		("Ada", "shape", "perceived"),
		("Bo", "approve", "formal"),
		("Cy", "approve", "perceived"),
		("Di", "fund", ""),
	] {
		let person = world
			.spawn((ChildOf(page), Person, Name::new(name.to_string())))
			.id();
		world.spawn((ChildOf(person), Moves(hall), Effect {
			sign: kind.into(),
			basis: basis.into(),
			..default()
		}));
	}
	let view = InfluenceView {
		title: "Who can move this".into(),
		decisions: vec!["Choice".into()],
		holders: vec!["Person".into()],
		powers: vec!["Moves".into()],
		kind: Some(field("Effect.sign")),
		basis: Some(field("Effect.basis")),
		select: "repair-the-hall".into(),
		..default()
	};
	let html = draw(&mut world, page, view);
	html.as_str()
		.xpect_contains(">can block</text>")
		.xpect_contains("network-dash-0")
		.xpect_contains("network-dash-1")
		.xpect_contains("network-dash-unknown");
	text(&html)
		.xpect_contains("Repair the hall: 4 powers known.")
		.xpect_contains(
			"Can approve Bo, formal Cy, perceived Can fund Di, basis unknown \
			 Can block , nobody known Can shape Ada, perceived",
		)
		.xpect_contains("Other decisions: Paint the fence");
}

/// What a view draws is the same whichever order its entities were spawned
/// in.
#[beet_core::test]
fn are_the_same_in_any_order() {
	let water = |reversed: bool| {
		let mut world = world();
		let page = world.spawn(Element::new("main")).id();
		let store = world
			.spawn((ChildOf(page), Store {
				name: "The dam".into(),
				opening: Some(40.),
				unit: "ML".into(),
				..default()
			}))
			.id();
		for (name, fills) in in_order(reversed, &[
			("Rain", true),
			("Supply", false),
			("Creek", true),
			("Evaporation", false),
		]) {
			let mut flow = world.spawn((ChildOf(page), Release {
				name: name.into(),
				amount: "2".into(),
				year: "2024".into(),
				..default()
			}));
			match fills {
				true => flow.insert(FilledInto(store)),
				false => flow.insert(DrawnFrom(store)),
			};
		}
		draw(&mut world, page, stock_flow())
	};
	water(true).xpect_eq(water(false));

	let queue = |reversed: bool| {
		let mut world = world();
		let page = world.spawn(Element::new("main")).id();
		let factors = in_order(reversed, &["Queue", "Wait", "Staff"])
			.into_iter()
			.map(|name| {
				let factor =
					(ChildOf(page), Factor, Name::new(name.to_string()));
				(name, world.spawn(factor).id())
			})
			.collect::<HashMap<_, _>>();
		for (from, to, sign) in in_order(reversed, &[
			("Queue", "Wait", "+"),
			("Wait", "Queue", "-"),
			("Wait", "Staff", "+"),
			("Staff", "Queue", "-"),
		]) {
			world.spawn((ChildOf(factors[from]), Moves(factors[to]), Effect {
				sign: sign.into(),
				..default()
			}));
		}
		draw(&mut world, page, causal_loop())
	};
	queue(true).xpect_eq(queue(false));

	let decided = |reversed: bool| {
		let mut world = world();
		let page = world.spawn(Element::new("main")).id();
		let hall = world
			.spawn((ChildOf(page), Choice, Name::new("Repair the hall")))
			.id();
		for name in in_order(reversed, &["Ada", "Bo", "Cy"]) {
			let person = world
				.spawn((ChildOf(page), Person, Name::new(name.to_string())))
				.id();
			world.spawn((ChildOf(person), Moves(hall), Effect {
				sign: "approve".into(),
				basis: "formal".into(),
				..default()
			}));
		}
		draw(&mut world, page, InfluenceView {
			title: "Who can move this".into(),
			decisions: vec!["Choice".into()],
			holders: vec!["Person".into()],
			powers: vec!["Moves".into()],
			kind: Some(field("Effect.sign")),
			basis: Some(field("Effect.basis")),
			..default()
		})
	};
	decided(true).xpect_eq(decided(false));
}

/// `items` as given, or last to first.
fn in_order<T: Copy>(reversed: bool, items: &[T]) -> Vec<T> {
	match reversed {
		true => items.iter().rev().copied().collect(),
		false => items.to_vec(),
	}
}

/// All three are authored as text beside what they draw, a number no
/// document gives left unknown rather than read as nothing.
#[beet_core::test]
fn are_authored_as_markup() {
	let mut world = world();
	let page = world.spawn(Element::new("main")).id();
	let body = BsxParser::body(
		&world,
		r#"<Store bx:ref="dam" name="The dam" unit="ML" opening=40 closing=45/>
		<Release name="Rain" amount="12" year="2024" {FilledInto($entity:dam)}/>
		<Release name="Supply" amount="8" year="2024" {DrawnFrom($entity:dam)}/>
		<Release name="Evaporation" amount="2" year="2024" {DrawnFrom($entity:dam)}/>
		<Store name="The tank" unit="ML"/>
		<StockFlowView title="The dam" during="2024"
			stocks=["Store"] flows=["Release"] from="DrawnFrom" to="FilledInto"
			label=["Store.name", "Release.name"] unit=["Store.unit"] period=["Release.year"]
			opening="Store.opening" closing="Store.closing" amount="Release.amount"/>
		<Factor bx:ref="queue" {(Name("Queue"), Moves($entity:wait), Effect{sign:"+"})}/>
		<Factor bx:ref="wait" {(Name("Wait"), Moves($entity:queue), Effect{sign:"-", delay:"a month"})}/>
		<CausalLoopView title="Why the queue settles" nodes=["Factor"] links=["Moves"]
			sign="Effect.sign" delay="Effect.delay" explanation="Effect.account"/>
		<Choice bx:ref="hall" {Name("Repair the hall")}/>
		<Person {(Name("Bo"), Moves($entity:hall), Effect{sign:"approve", basis:"formal"})}/>
		<InfluenceView title="Who can move this" decisions=["Choice"] holders=["Person"]
			powers=["Moves"] kind="Effect.sign" basis="Effect.basis"/>"#,
	)
	.unwrap();
	let entity = world.spawn(ChildOf(page)).id();
	world.entity_mut(entity).insert_template(body).unwrap();
	text(&served(&mut world, page))
		.xpect_contains(
			"The dam opened at 40 ML, 12 ML in and 10 ML out, so it closes at \
			 42 ML. It was reported at 45 ML, leaving 3 ML unexplained.",
		)
		.xpect_contains("The tank is incomplete")
		.xnot()
		.xpect_contains("saying no period")
		.xpect_contains("B1, balancing: Queue → Wait → Queue")
		.xpect_contains("Repair the hall: 1 power known.");
}

/// A terminal draws no picture, so it shows what is said beneath one.
#[beet_core::test]
fn read_as_text_in_a_terminal() {
	let mut world = with_types(
		(CharcellPlugin, MaterialStylePlugin::default(), VectorPlugin)
			.into_world(),
	);
	let (page, _) = dam(&mut world, "2", Some(45.));
	let factor = |world: &mut World, name: &str| {
		world
			.spawn((ChildOf(page), Factor, Name::new(name.to_string())))
			.id()
	};
	let (queue, wait) =
		(factor(&mut world, "Queue"), factor(&mut world, "Wait"));
	for (from, to, sign) in [(queue, wait, "+"), (wait, queue, "-")] {
		world.entity_mut(from).insert((Moves(to), Effect {
			sign: sign.into(),
			..default()
		}));
	}
	draw(&mut world, page, stock_flow());
	draw(&mut world, page, causal_loop());
	let text = CharcellRenderer
		.render(&mut RenderContext::new(
			&mut world,
			page,
			&RequestParts::get("/").with_accept(MediaType::Charcell),
		))
		.unwrap()
		.to_string();
	text.as_str()
		.xpect_contains("leaving 3 ML")
		.xpect_contains("B1, balancing")
		.xpect_contains("More Wait, less Queue")
		.xnot()
		.xpect_contains("network-");
	// none of a picture's words are read as prose above it
	text.lines()
		.filter(|line| ["Rain", "B1"].contains(&line.trim()))
		.count()
		.xpect_eq(0);
}
