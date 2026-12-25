//! Installing [`Chart`].
use crate::prelude::*;
use beet_ui::style::DrawSet;
use beet_ui::style::ResolveStylesSet;
use beet_ui::style::TypedInlineTokensSet;

/// Installs [`Chart`], the `charts` feature of a runtime.
#[derive(Default)]
pub struct ChartPlugin;

impl Plugin for ChartPlugin {
	fn build(&self, app: &mut App) { app.install_types::<Chart>(); }
}

/// `app.install_types::<Chart>()`: the types a chart is authored with, its
/// style, and the systems keeping what it draws in step with its figures.
impl TypeInstaller for Chart {
	fn install(app: &mut App) {
		app.install_types::<(
			StylePlugin,
			ShapeView,
			LineShape,
			PathShape,
			CircleShape,
			PolygonShape,
			RectShape,
			TextShape,
		)>()
		.register_type::<Self>()
		.register_type::<ChartGroup>()
		.register_type::<ChartSeries>()
		.register_type::<ChartPoint>()
		.register_type::<ChartDetail>()
		.register_type::<ChartKind>()
		.register_type::<ChartBasis>()
		.register_type::<Option<ChartKind>>()
		.register_type::<Option<ChartBasis>>();
		ChartStyle::install(app);
		app.add_systems(
			PostParseTree,
			draw_charts
				.run_if(charts_may_have_changed)
				.after(TypedInlineTokensSet)
				.before(DrawSet)
				.before(ShapeSyncSet)
				.before(ResolveStylesSet),
		)
		.add_systems(
			PostUpdate,
			draw_charts
				.run_if(charts_may_have_changed)
				.before(ShapeSyncSet),
		)
		.add_systems(PostParseTree, draw_chart_cells.in_set(SurfaceReflowSet));
	}
}

/// Run condition: a chart is in the world and something one is read from
/// changed.
fn charts_may_have_changed(
	charts: Query<(), With<Chart>>,
	changed: Query<
		(),
		Or<(
			Changed<Chart>,
			Changed<ChartGroup>,
			Changed<ChartSeries>,
			Changed<ChartPoint>,
			Changed<ChartDetail>,
			Changed<Value>,
			Changed<Children>,
			Changed<Element>,
		)>,
	>,
	mut undetailed: RemovedComponents<ChartDetail>,
	mut childless: RemovedComponents<Children>,
) -> bool {
	let removed = undetailed.read().count() + childless.read().count() > 0;
	!charts.is_empty() && (removed || !changed.is_empty())
}

/// ECS system: read each chart's figures and draw the ones that differ.
fn draw_charts(world: &mut World) -> Result {
	let charts = world
		.query_filtered::<Entity, With<Chart>>()
		.iter(world)
		.collect::<Vec<_>>();
	let read = world.with_state::<ChartReader, _>(|reader| {
		charts
			.into_iter()
			.map(|chart| Ok((chart, reader.read(chart)?)))
			.collect::<Result<Vec<_>>>()
	})?;
	for (chart, data) in read {
		let is_drawn = world.get::<ChartData>(chart) == Some(&data)
			&& has_view(world, chart);
		if !is_drawn {
			draw_chart(world, chart, &data);
			world.entity_mut(chart).insert(data);
		}
	}
	Ok(())
}

/// Whether `chart` still holds its picture, which a document read again
/// replaces with the rest of its children.
fn has_view(world: &World, chart: Entity) -> bool {
	world.get::<Children>(chart).is_some_and(|children| {
		children
			.iter()
			.any(|child| world.get::<ChartView>(child).is_some())
	})
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::shape::shape_test_ext;
	use beet_ui::prelude::style::properties::FillProp;
	use beet_ui::style::material::MaterialStylePlugin;

	/// A garden's harvest: a year with no figure, a year no row names, an
	/// estimate from somewhere and a report that links there.
	const HARVEST: &str = r#"
<Chart title="Beets picked" unit="kilograms">
	<table>
		<tr><th>Year</th><th>North bed</th><th>South bed</th></tr>
		<tr><td>2019</td><td>1,200</td><td>800</td></tr>
		<tr><td>2020</td><td></td><td>840</td></tr>
		<tr><td>2021</td><td {ChartDetail{basis:Estimated, source:"the picker's diary"}}>1,310</td><td>900</td></tr>
		<tr><td>2023</td><td {ChartDetail{basis:Reported, source:"Almanac", link:"/almanac"}}>1,250</td><td>610</td></tr>
	</table>
</Chart>"#;

	/// A runtime showing `document` in a terminal `width` wide, and where it
	/// is.
	fn terminal(document: &str, width: u32) -> (App, Entity) {
		let mut app = App::new();
		app.add_plugins((
			CharcellPlugin,
			MaterialStylePlugin::default(),
			VectorPlugin,
		));
		let root = spawn(app.world_mut(), document);
		app.world_mut()
			.entity_mut(root)
			.insert(FlexBuffer::new(width));
		app.world_mut().run_schedule(PostParseTree);
		(app, root)
	}

	/// What the terminal `root` shows, blank ends trimmed.
	fn shown(app: &mut App, root: Entity) -> String {
		app.world_mut()
			.entity_mut(root)
			.take::<FlexBuffer>()
			.unwrap()
			.render_plain()
			.lines()
			.map(|line| line.trim_end())
			.collect::<Vec<_>>()
			.join("\n")
	}

	fn spawn(world: &mut World, document: &str) -> Entity {
		let body = BsxParser::body(world, document).unwrap();
		world.spawn_template(body).unwrap().id()
	}

	/// Each mark in `world` as its words, in the order drawn.
	fn marks(world: &mut World) -> Vec<String> {
		let mut marks = world
			.query::<&ChartMark>()
			.iter(world)
			.map(|mark| mark.words.to_string())
			.collect::<Vec<_>>();
		marks.sort();
		marks
	}

	/// The attribute `name` of the part of a chart keyed `key`.
	fn attribute(world: &mut World, key: &str, name: &str) -> String {
		let part = part(world, key);
		shape_test_ext::attribute(world, part, name).unwrap()
	}

	/// The classes of the part of a chart keyed `key`.
	fn classes(world: &mut World, key: &str) -> Vec<String> {
		let part = part(world, key);
		let mut classes = world
			.get::<Classes>(part)
			.unwrap()
			.iter()
			.map(|class| class.as_selector().to_string())
			.collect::<Vec<_>>();
		classes.sort();
		classes
	}

	/// The part of a chart keyed `key`.
	fn part(world: &mut World, key: &str) -> Entity {
		world
			.query::<(Entity, &ChartPart)>()
			.iter(world)
			.find(|(_, part)| part.key() == key)
			.unwrap()
			.0
	}

	/// The words each part keyed under `key` writes.
	fn words(world: &mut World, key: &str) -> Vec<String> {
		let mut words = world
			.query::<(&ChartPart, &TextShape)>()
			.iter(world)
			.filter(|(part, _)| part.key().starts_with(key))
			.map(|(part, text)| (part.key().clone(), text.text.to_string()))
			.collect::<Vec<_>>();
		words.sort();
		words.into_iter().map(|(_, text)| text).collect()
	}

	/// How far down each mark of `world` is, by its figure.
	fn heights(world: &mut World) -> Vec<(f64, f32)> {
		let mut heights = world
			.query::<(&ChartMark, &Transform)>()
			.iter(world)
			.map(|(mark, place)| (mark.value.unwrap(), place.translation.y))
			.collect::<Vec<_>>();
		heights.sort_by(|first, second| first.0.total_cmp(&second.0));
		heights
	}

	/// One document is an svg on a page and characters in a terminal, of the
	/// same figures, its table beside either.
	#[beet_core::test]
	fn one_document_draws_on_both() {
		let (mut app, root) = terminal(HARVEST, 72);
		let world = app.world_mut();
		let on_terminal = marks(world);
		shown(&mut app, root).xpect_snapshot();
		let mut world = shape_test_ext::world();
		let root = spawn(&mut world, HARVEST);
		world.run_schedule(PostParseTree);
		marks(&mut world).xpect_eq(on_terminal).xpect_eq(vec![
			"North bed, 2019: 1,200 kilograms",
			"North bed, 2021: 1,310 kilograms, estimated, from the picker's diary",
			"North bed, 2023: 1,250 kilograms, reported, from Almanac",
			"South bed, 2019: 800 kilograms",
			"South bed, 2020: 840 kilograms",
			"South bed, 2021: 900 kilograms",
			"South bed, 2023: 610 kilograms",
		]);
		let (html, _) = shape_test_ext::web(&mut world, root);
		html.xpect_contains("<figure class=\"chart\">")
			.xpect_contains(
				"aria-label=\"Line chart: Beets picked, in kilograms. North bed; \
			 South bed, 2019 to 2023. No data for North bed 2020, 2022; \
			 South bed 2022.\"",
			)
			.xpect_contains("<title>South bed, 2023: 610 kilograms</title>")
			.xpect_contains("<a href=\"/almanac\">Almanac</a>: North bed 2023")
			.xpect_contains("<td>1,310</td>");
	}

	/// What a few figures rest on is read at once, and what many do unfolded.
	#[beet_core::test]
	fn many_notes_are_folded() {
		let html = |count: usize| {
			let mut world = shape_test_ext::world();
			let points = (0..count)
				.map(|index| {
					let point = ChartPoint {
						period: (2000 + index).to_string().into(),
						value: Some(index as f64),
					};
					let detail = ChartDetail {
						source: format!("Page {index}").into(),
						..default()
					};
					(point, detail)
				})
				.collect::<Vec<_>>();
			let root = world
				.spawn((Chart::default(), children![(
					ChartSeries::default(),
					Children::spawn(SpawnIter(points.into_iter()))
				)]))
				.id();
			world.run_schedule(PostParseTree);
			shape_test_ext::web(&mut world, root).0
		};
		let folded = "<summary>What the figures rest on</summary>";
		html(3)
			.xpect_contains("Page 2")
			.xnot()
			.xpect_contains(folded);
		html(20).xpect_contains("Page 19").xpect_contains(folded);
	}

	/// A year with no figure, blank in its row or with no row at all, breaks
	/// the line, and no mark says zero.
	#[beet_core::test]
	fn a_missing_year_breaks_the_line() {
		let (mut app, root) = terminal(HARVEST, 72);
		let world = app.world_mut();
		// 2019, 2021 and 2023, each apart
		attribute(world, "line/0", "d")
			.matches('M')
			.count()
			.xpect_eq(3);
		attribute(world, "line/0", "d").xnot().xpect_contains("L");
		// 2019 to 2021, and 2023
		let south = attribute(world, "line/1", "d");
		south.matches('M').count().xpect_eq(2);
		south.matches('L').count().xpect_eq(2);
		classes(world, "gap/0/2022").xpect_eq(vec!["chart-gap"]);
		marks(world)
			.iter()
			.any(|words| words.contains("2022") || words.contains(": 0"))
			.xpect_false();
		shown(&mut app, root).xpect_contains("░ × no data");
	}

	/// A figure edited moves its own mark and the line through it, every
	/// other shape left as it was.
	#[beet_core::test]
	fn a_value_redraws_its_mark_alone() {
		let (mut app, _) = terminal(HARVEST, 72);
		let world = app.world_mut();
		let (mark, cell) = world
			.query::<(&ChartMark, &ChartMarkOf)>()
			.iter(world)
			.find(|(mark, _)| mark.value == Some(840.))
			.map(|(mark, datum)| (mark.period.clone(), datum.0))
			.unwrap();
		mark.as_str().xpect_eq("2020");
		let text = world.get::<Children>(cell).unwrap()[0];
		world.clear_trackers();
		world.entity_mut(text).insert(Value::str("700"));
		world.run_schedule(PostParseTree);
		let mut changed = world
			.query::<Ref<ChartPart>>()
			.iter(world)
			.filter(|part| part.is_changed())
			.map(|part| part.key().to_string())
			.collect::<Vec<_>>();
		changed.sort();
		changed.xpect_eq(vec!["line/1".to_string(), format!("mark/{cell}")]);
		marks(world)
			.iter()
			.any(|words| words == "South bed, 2020: 700 kilograms")
			.xpect_true();
	}

	/// One figure, none, and one a thousand times the rest are each still
	/// read.
	#[beet_core::test]
	fn extremes_are_still_read() {
		let table = |rows: &[(u32, f64)]| {
			let rows = rows
				.iter()
				.map(|(year, value)| {
					format!("<tr><td>{year}</td><td>{value}</td></tr>")
				})
				.collect::<String>();
			format!(
				"<Chart unit=\"jars\"><table><tr><th>Year</th><th>Jars</th>\
				 </tr>{rows}</table></Chart>"
			)
		};
		let (mut app, root) = terminal(&table(&[(2021, 42.)]), 60);
		words(app.world_mut(), "value").xpect_eq(vec!["42"]);
		shown(&mut app, root).xpect_contains("● 42");

		let (mut app, root) = terminal(&table(&[]), 60);
		words(app.world_mut(), "").xpect_eq(vec!["No data", "jars"]);
		shown(&mut app, root).xpect_contains("No data");

		let rows = [(2019, 12.), (2020, 9.), (2021, 14000.), (2022, 15.)];
		let (mut app, root) = terminal(&table(&rows), 60);
		words(app.world_mut(), "value").xpect_eq(vec!["↑ 14,000"]);
		let heights = heights(app.world_mut());
		// the rest take the scale, the one past it on its edge
		(heights[0].1 - heights[2].1).xpect_greater_than(150.);
		heights[3].1.xpect_less_or_equal_to(heights[2].1);
		shown(&mut app, root).xpect_contains("↑14,000");
	}

	/// A table is read as a person reads it: a formula by its answer, a
	/// footer's total and a column of remarks left out.
	#[beet_core::test]
	fn reads_a_table_as_a_person_would() {
		let document = r#"
<Chart unit="$" kind=Bar>
	<table>
		<thead><tr><th>Item</th><th>Price</th><th>Cost</th><th>Remark</th></tr></thead>
		<tbody>
			<tr><td>Beets</td><td>1,200</td><td data-formula="Price * 2"></td><td>sweet</td></tr>
			<tr><td>Brine</td><td>-4.5</td><td data-formula="Price * 2"></td><td></td></tr>
		</tbody>
		<tfoot><tr><td>Total</td><td data-formula="sum(Price)"></td><td></td><td></td></tr></tfoot>
	</table>
</Chart>"#;
		let mut world = (
			MinimalPlugins,
			RecordPlugin,
			ParsePlugin,
			MaterialStylePlugin::default(),
			VectorPlugin,
		)
			.into_world();
		spawn(&mut world, document);
		RecordSync::settle(&mut world);
		world.run_schedule(PostParseTree);
		marks(&mut world).xpect_eq(vec![
			"Cost, Beets: $2,400",
			"Cost, Brine: -$9",
			"Price, Beets: $1,200",
			"Price, Brine: -$4.5",
		]);
	}

	/// Figures written as entities draw as a table's do, and are given a
	/// table of their own.
	#[beet_core::test]
	fn entities_are_figures_too() {
		let document = r#"
<Chart title="Beets picked" unit="kilograms" kind=Bar>
	<ChartSeries name="North bed">
		<ChartPoint period="2021-22" value=120 {ChartDetail{basis:Measured}}/>
		<ChartPoint period="2022-23"/>
		<ChartPoint period="2023-24" value=90/>
	</ChartSeries>
	<ChartSeries name="Rain" kind=Line>
		<ChartPoint period="2023-24" value=40/>
	</ChartSeries>
</Chart>"#;
		let mut world = shape_test_ext::world();
		let root = spawn(&mut world, document);
		world.run_schedule(PostParseTree);
		marks(&mut world).xpect_eq(vec![
			"North bed, 2021-22: 120 kilograms, measured",
			"North bed, 2023-24: 90 kilograms",
			"Rain, 2023-24: 40 kilograms",
		]);
		let (html, _) = shape_test_ext::web(&mut world, root);
		html.xpect_contains("<summary>The figures as a table</summary>")
			.xpect_contains(
				"<tr><th scope=\"row\">2022-23</th><td>no data</td>\
				 <td>no data</td></tr>",
			);
		// a figure taken away takes its mark
		let point = world
			.query::<(Entity, &ChartPoint)>()
			.iter(&world)
			.find(|(_, point)| point.value == Some(40.))
			.unwrap()
			.0;
		world.entity_mut(point).despawn();
		world.run_schedule(PostParseTree);
		marks(&mut world).len().xpect_eq(2);
	}

	/// Each group has a panel, every panel on one scale, and a table
	/// anywhere in the document is drawn by its `id`.
	#[beet_core::test]
	fn groups_share_a_scale() {
		let document = r#"
<main>
	<Chart table="beds"/>
	<table id="other"><tr><th>Year</th><th>Rain</th></tr><tr><td>2021</td><td>9000</td></tr></table>
	<table id="beds">
		<tr><th></th><th colspan=2>North</th><th colspan=2>South</th></tr>
		<tr><th>Year</th><th>Picked</th><th>Sold</th><th>Picked</th><th>Sold</th></tr>
		<tr><td>2021</td><td>4</td><td>3</td><td>40</td><td>31</td></tr>
		<tr><td>2022</td><td>5</td><td>2</td><td>44</td><td>30</td></tr>
	</table>
</main>"#;
		let mut world = shape_test_ext::world();
		spawn(&mut world, document);
		world.run_schedule(PostParseTree);
		words(&mut world, "heading").xpect_eq(vec!["North", "South"]);
		let scale = words(&mut world, "tick/0");
		words(&mut world, "tick/1")
			.xpect_eq(scale)
			.xpect_eq(vec!["0", "10", "20", "30", "40", "50"]);
		// a series is one color in every panel
		for (series, color) in [(0, 1), (1, 2), (2, 1), (3, 2)] {
			classes(&mut world, &format!("line/{series}")).xpect_eq(vec![
				"chart-line".to_string(),
				format!("chart-stroke-{color}"),
			]);
		}
	}

	/// A rule on a mark recolors it on a page and in a terminal, where the
	/// cell it is drawn in is its own.
	#[beet_core::test]
	fn a_mark_is_styled_as_any_element() {
		let (mut app, _) = terminal(HARVEST, 72);
		let world = app.world_mut();
		let red = Paint::parse("#FF0000").unwrap();
		world
			.global_mut()
			.get_mut::<RuleSet>()
			.unwrap()
			.insert_rule(Rule::class("chart-mark").with_value(FillProp, red));
		world.run_schedule(PostParseTree);
		let mark = world
			.query::<(Entity, &ChartMark)>()
			.iter(world)
			.find(|(_, mark)| mark.value == Some(1250.))
			.unwrap()
			.0;
		let drawing = world.query::<&CellDrawing>().single(world).unwrap();
		let cell = drawing
			.cells
			.iter()
			.map(|(_, cell)| cell)
			.find(|cell| cell.entity == Some(mark))
			.unwrap();
		cell.symbol.as_deref().xpect_eq(Some("◆"));
		cell.link.as_deref().xpect_eq(Some("/almanac"));
		cell.style
			.foreground
			.xpect_eq(Some(Color::srgb(1., 0., 0.)));
	}
}
