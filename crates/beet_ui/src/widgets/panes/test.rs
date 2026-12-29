//! Panes of the two test subjects and a page's own content, arranged by keys
//! alone on a terminal and on a panel of pixels.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyCode;

/// Two views and a page's own words, a column each, filling the surface.
const DESK: &str = r#"
<Panes id="desk" bx:token:height=ViewportHeight(100.0)>
	<Pane title="echo"><PaneTabs/><PaneBody><EchoView {View{subject:"echo"}}/></PaneBody></Pane>
	<Pane title="pattern" column=1><PaneTabs/><PaneBody><PatternView aria-label="pattern" {View{subject:"pattern"}}>gone</PatternView></PaneBody></Pane>
	<Pane title="notes" column=2><PaneTabs/><PaneBody><p>words</p></PaneBody></Pane>
</Panes>
"#;

const ALT: &[KeyCode] = &[KeyCode::AltLeft];
const SHIFT_ALT: &[KeyCode] = &[KeyCode::ShiftLeft, KeyCode::AltLeft];
const CONTROL_ALT: &[KeyCode] = &[KeyCode::ControlLeft, KeyCode::AltLeft];

/// The pane of `surface` titled `title`.
fn pane(desk: &mut Desk, surface: Entity, title: &str) -> Entity {
	desk.world()
		.with_state::<(Query<(Entity, &Pane)>, SurfaceQuery), _>(
			|(panes, surfaces)| {
				panes
					.iter()
					.find(|(entity, pane)| {
						pane.title == title
							&& surfaces.matches(*entity, surface)
					})
					.map(|(entity, _)| entity)
					.unwrap()
			},
		)
}

/// The panes of `surface` as they sit, each column's titles joined by `/` where
/// stacked and by `|` where tabs, the one shown in brackets, then the current
/// pane.
fn arrangement(desk: &mut Desk, surface: Entity) -> String {
	let any = pane_of_surface(desk, surface);
	desk.world()
		.with_state::<(PaneQuery, Query<(), With<CurrentPane>>), _>(
			|(panes, current)| {
				let container = panes.container_of(any).unwrap();
				let title = |pane: Entity| {
					let title = &panes.get(pane).unwrap().title;
					match current.contains(pane) {
						true => format!("*{title}"),
						false => title.to_string(),
					}
				};
				panes
					.columns(container)
					.into_iter()
					.map(|column| match column.tabbed {
						true => column
							.panes
							.iter()
							.enumerate()
							.map(|(row, (pane, _))| match row == column.shown {
								true => format!("[{}]", title(*pane)),
								false => title(*pane),
							})
							.collect::<Vec<_>>()
							.join("|"),
						false => column
							.panes
							.iter()
							.map(|(pane, _)| title(*pane))
							.collect::<Vec<_>>()
							.join("/"),
					})
					.collect::<Vec<_>>()
					.join(" ")
			},
		)
}

/// Any pane of `surface`.
fn pane_of_surface(desk: &mut Desk, surface: Entity) -> Entity {
	desk.world()
		.with_state::<(Query<Entity, With<Pane>>, SurfaceQuery), _>(
			|(panes, surfaces)| {
				panes
					.iter()
					.find(|pane| surfaces.matches(*pane, surface))
					.unwrap()
			},
		)
}

/// Each pane is painted where it sits on both surfaces, headed by its title.
#[beet_core::test]
fn divides_a_box_on_both_surfaces() {
	let mut desk = Desk::new();
	for surface in desk.surfaces() {
		desk.open(surface, DESK);
	}
	let echo = desk.echo;
	desk.world().get_mut::<EchoSubject>(echo).unwrap().typed =
		"hello world, again".into();
	desk.settle();
	desk.host.frame_plain().xpect_snapshot();
	desk.picture().xpect_file_snapshot_as("divided_panes");
	// stacked over the pattern
	for surface in desk.surfaces() {
		let echo = pane(&mut desk, surface, "echo");
		desk.world().trigger(ArrangePane {
			entity: echo,
			op: PaneOp::Move(PaneSide::Right),
		});
	}
	desk.settle();
	desk.host.frame_plain().xpect_snapshot();
	desk.picture().xpect_file_snapshot_as("stacked_panes");
}

/// The keyboard alone focuses, stacks, tabs, moves and closes panes, and a
/// focused view takes its subject's lease.
#[beet_core::test]
fn arranges_by_keys_alone() {
	let mut desk = Desk::new();
	for surface in desk.surfaces() {
		desk.open(surface, DESK);
		arrangement(&mut desk, surface).xpect_eq("echo pattern notes");
		// from the first, as nothing is focused
		desk.chord(surface, ALT, KeyCode::ArrowRight);
		arrangement(&mut desk, surface).xpect_eq("echo *pattern notes");
		let pattern = desk.pattern;
		let view = desk.view(surface, pattern);
		desk.focused(surface).xpect_eq(Some(view));
		// focusing takes a free lease and never another view's, pressing does
		if surface == desk.panel {
			(desk.holder_of(pattern) == Some(view)).xpect_false();
			desk.press(surface, KeyCode::Enter, Key::Enter, "\n");
		}
		desk.holder_of(pattern).xpect_eq(Some(view));
		// a view holding the lease still keeps these
		desk.chord(surface, ALT, KeyCode::ArrowRight);
		arrangement(&mut desk, surface).xpect_eq("echo pattern *notes");
		// alone, it joins the column beside it
		desk.chord(surface, CONTROL_ALT, KeyCode::ArrowLeft);
		arrangement(&mut desk, surface).xpect_eq("echo pattern/*notes");
		desk.chord(surface, CONTROL_ALT, KeyCode::ArrowUp);
		arrangement(&mut desk, surface).xpect_eq("echo *notes/pattern");
		desk.chord(surface, ALT, KeyCode::KeyT);
		arrangement(&mut desk, surface).xpect_eq("echo [*notes]|pattern");
		desk.chord(surface, ALT, KeyCode::PageDown);
		arrangement(&mut desk, surface).xpect_eq("echo notes|[*pattern]");
		desk.chord(surface, ALT, KeyCode::PageDown);
		arrangement(&mut desk, surface).xpect_eq("echo [*notes]|pattern");
		desk.chord(surface, ALT, KeyCode::PageUp);
		desk.chord(surface, ALT, KeyCode::ArrowLeft);
		arrangement(&mut desk, surface).xpect_eq("*echo notes|[pattern]");
		// beside a column of tabs is the one it shows
		desk.chord(surface, ALT, KeyCode::ArrowRight);
		arrangement(&mut desk, surface).xpect_eq("echo notes|[*pattern]");
		// out of its column, into one of its own
		desk.chord(surface, CONTROL_ALT, KeyCode::ArrowRight);
		arrangement(&mut desk, surface).xpect_eq("echo [notes] *pattern");
	}
}

/// Closing a view leaves its subject running and gives up its lease, and the
/// pane is there to show again where it was. One of a page's own is gone.
#[beet_core::test]
fn closes_a_view_and_never_its_subject() {
	let mut desk = Desk::new();
	let echo = desk.echo;
	let host = desk.host.host;
	desk.open(host, DESK);
	desk.chord(host, ALT, KeyCode::ArrowLeft);
	let echo_pane = pane(&mut desk, host, "echo");
	desk.world().trigger(ArrangePane {
		entity: echo_pane,
		op: PaneOp::Show,
	});
	desk.settle();
	desk.holder_of(echo).is_some().xpect_true();
	desk.chord(host, ALT, KeyCode::KeyW);
	arrangement(&mut desk, host).xpect_eq("*pattern notes");
	desk.world().get_entity(echo).is_ok().xpect_true();
	desk.holder_of(echo).xpect_none();
	desk.host.frame_plain().xnot().xpect_contains("echo");
	// shown again, it is typed into
	desk.world().trigger(ArrangePane {
		entity: echo_pane,
		op: PaneOp::Show,
	});
	desk.settle();
	arrangement(&mut desk, host).xpect_eq("*echo pattern notes");
	desk.press(host, KeyCode::KeyA, Key::Character("a".into()), "a");
	desk.typed().xpect_eq("a");
	// a pane of the page's own words
	desk.chord(host, ALT, KeyCode::ArrowRight);
	desk.chord(host, ALT, KeyCode::ArrowRight);
	let notes = pane(&mut desk, host, "notes");
	desk.chord(host, ALT, KeyCode::KeyW);
	arrangement(&mut desk, host).xpect_eq("echo *pattern");
	desk.world().get_entity(notes).is_err().xpect_true();
}

/// An edge moves a step at a time, one side giving what the other takes and
/// neither going below its least.
#[beet_core::test]
fn moves_the_edge_between_panes() {
	let mut desk = Desk::new();
	let host = desk.host.host;
	desk.open(host, DESK);
	let widths = |desk: &mut Desk| {
		["echo", "pattern", "notes"].map(|title| {
			let pane = pane(desk, host, title);
			let width = desk.world().get::<Pane>(pane).unwrap().width;
			(width * 100.).round() as u32
		})
	};
	widths(&mut desk).xpect_eq([100, 100, 100]);
	desk.chord(host, SHIFT_ALT, KeyCode::ArrowRight);
	widths(&mut desk).xpect_eq([115, 85, 100]);
	desk.chord(host, SHIFT_ALT, KeyCode::ArrowLeft);
	widths(&mut desk).xpect_eq([100, 100, 100]);
	(0..20).for_each(|_| desk.chord(host, SHIFT_ALT, KeyCode::ArrowRight));
	widths(&mut desk).xpect_eq([170, 30, 100]);
	// a stack has no edge to move here, so nothing moves
	desk.chord(host, SHIFT_ALT, KeyCode::ArrowDown);
	widths(&mut desk).xpect_eq([170, 30, 100]);
}

/// Pressing a tab shows its pane, whichever pane it is drawn in.
#[beet_core::test]
fn shows_the_tab_pressed() {
	let mut desk = Desk::new();
	let host = desk.host.host;
	desk.open(
		host,
		r#"
<Panes bx:token:height=ViewportHeight(100.0)>
	<Pane title="first" tabbed=true shown=true><PaneTabs/><PaneBody><p>one</p></PaneBody></Pane>
	<Pane title="second" row=1 tabbed=true><PaneTabs/><PaneBody><p>two</p></PaneBody></Pane>
</Panes>"#,
	);
	desk.host
		.frame_plain()
		.xpect_contains("one")
		.xnot()
		.xpect_contains("two");
	let second = pane(&mut desk, host, "second");
	let tab = desk
		.world()
		.query::<(Entity, &PaneTab)>()
		.iter(desk.host.app.world())
		.find(|(_, tab)| tab.0 == second)
		.unwrap()
		.0;
	desk.world().trigger(PointerUp::new(host)(tab));
	desk.settle();
	arrangement(&mut desk, host).xpect_eq("first|[*second]");
	desk.host
		.frame_plain()
		.xpect_contains("two")
		.xnot()
		.xpect_contains("one");
}

/// A page's own controls act on its panes, each in a row of a list: a subject
/// ended leaves its pane saying so and its neighbor alone, a view closed is
/// listed to be shown again, and the menu is a key away.
#[beet_core::test]
fn acts_from_the_page_around_its_panes() {
	let mut desk = Desk::new();
	let host = desk.host.host;
	desk.open(
		host,
		r#"
<div>
	<nav {PaneMenu}><button>open</button></nav>
	<ClosedPanes/>
	<Panes bx:token:height=ViewportHeight(50.0)>
		<Entity>
			<Pane title="echo">
				<PaneTabs/><WithoutSubject>ended</WithoutSubject>
				<PaneBody><EchoView {View{subject:"echo"}}/></PaneBody>
			</Pane>
		</Entity>
		<Entity>
			<Pane title="pattern" column=1>
				<PaneTabs/><WithoutSubject>ended</WithoutSubject>
				<PaneBody><PatternView {View{subject:"pattern"}}/></PaneBody>
			</Pane>
		</Entity>
	</Panes>
</div>"#,
	);
	let ended =
		|desk: &mut Desk| desk.host.frame_plain().matches("ended").count();
	arrangement(&mut desk, host).xpect_eq("echo pattern");
	ended(&mut desk).xpect_eq(0);
	desk.chord(host, SHIFT_ALT, KeyCode::KeyW);
	let echo = desk.echo;
	desk.world().get_entity(echo).is_err().xpect_true();
	ended(&mut desk).xpect_eq(1);
	arrangement(&mut desk, host).xpect_eq("echo pattern");
	// a pane showing nothing that is here is gone, and any other only closed
	desk.chord(host, ALT, KeyCode::KeyW);
	arrangement(&mut desk, host).xpect_eq("*pattern");
	desk.chord(host, ALT, KeyCode::KeyW);
	arrangement(&mut desk, host).xpect_eq("");
	desk.host.frame_plain().xpect_contains("pattern");
	let closed = desk
		.world()
		.query_filtered::<&Children, With<ClosedPanes>>()
		.single(desk.host.app.world())
		.unwrap()[0];
	desk.world().trigger(PointerUp::new(host)(closed));
	desk.settle();
	arrangement(&mut desk, host).xpect_eq("*pattern");
	desk.chord(host, ALT, KeyCode::KeyO);
	let focused = desk.focused(host).unwrap();
	desk.world()
		.with_state::<PaneQuery, _>(|panes| panes.first_of_menu(focused))
		.xpect_eq(Some(focused));
}

/// The one pane of a page is focused by an arrow, any of them, as the page
/// opens and from its menu.
///
/// REGRESSION: an arrow only ever went to the pane beside, so one found again
/// on the next launch was out of the keyboard's reach.
#[beet_core::test]
fn a_pane_alone_is_reached_by_an_arrow() {
	let mut desk = Desk::new();
	let host = desk.host.host;
	desk.open(
		host,
		r#"
<div>
	<nav {PaneMenu}><button>open</button></nav>
	<Panes bx:token:height=ViewportHeight(50.0)>
		<Pane title="echo"><PaneBody><EchoView {View{subject:"echo"}}/></PaneBody></Pane>
	</Panes>
</div>"#,
	);
	let echo = desk.echo;
	let view = desk.view(host, echo);
	arrangement(&mut desk, host).xpect_eq("echo");
	desk.chord(host, ALT, KeyCode::ArrowRight);
	desk.focused(host).xpect_eq(Some(view));
	desk.holder_of(echo).xpect_eq(Some(view));
	desk.chord(host, ALT, KeyCode::KeyO);
	(desk.focused(host) == Some(view)).xpect_false();
	desk.chord(host, ALT, KeyCode::ArrowUp);
	desk.focused(host).xpect_eq(Some(view));
}

/// A pane whose subject goes keeps its user, whose next `Tab` is at what the
/// pane then offers.
#[beet_core::test]
fn a_pane_keeps_its_user_as_its_subject_goes() {
	let mut desk = Desk::new();
	let host = desk.host.host;
	desk.open(
		host,
		r#"
<Panes bx:token:height=ViewportHeight(100.0)>
	<Pane title="pattern"><PaneBody><PatternView {View{subject:"pattern"}}/></PaneBody></Pane>
	<Pane title="echo" column=1>
		<PaneBody><EchoView {View{subject:"echo"}}/></PaneBody>
		<WithoutSubject><button>another</button></WithoutSubject>
	</Pane>
</Panes>"#,
	);
	let echo = desk.echo;
	let echo_view = desk.take(host, echo);
	desk.world().entity_mut(echo).despawn();
	desk.settle();
	desk.focused(host).xpect_eq(Some(echo_view));
	arrangement(&mut desk, host).xpect_eq("pattern *echo");
	desk.tab(host);
	let button = desk.focused(host).unwrap();
	desk.world()
		.get::<Element>(button)
		.unwrap()
		.tag()
		.xpect_eq("button");
	arrangement(&mut desk, host).xpect_eq("pattern *echo");
}

/// Two people at one server each have a page of their own, so what one asks of
/// panes from outside them, ie a menu, reaches their own alone.
///
/// REGRESSION: the page was taken for the top of the tree, which every session
/// of an ssh server shares.
#[beet_core::test]
fn sessions_of_one_server_keep_their_own_panes() {
	const MENU: &str = r#"
<div>
	<nav {PaneMenu}><button>open</button></nav>
	<Panes><Pane title="notes"><PaneBody><p>words</p></PaneBody></Pane></Panes>
</div>"#;
	let mut desk = Desk::new();
	let server = desk.world().spawn_empty().id();
	let pages = [0, 1].map(|_| {
		let session = desk.world().spawn(ChildOf(server)).id();
		let page = desk.open_in(SurfaceRef(session), MENU);
		desk.world().spawn((ChildOf(session), Portal::new(page)));
		page
	});
	desk.settle();
	for page in pages {
		desk.world()
			.with_state::<(PaneQuery, SurfaceQuery, Query<Entity, With<PaneMenu>>), _>(
				|(panes, surfaces, menus)| {
					let menu = menus
						.iter()
						.find(|menu| surfaces.share_root(*menu, page))
						.unwrap();
					let container = panes.container_of(menu).unwrap();
					surfaces.share_root(container, page).xpect_true();
					let control = panes.first_of_menu(container).unwrap();
					surfaces.share_root(control, page).xpect_true();
				},
			);
	}
}

/// A pane steps through what it has shown by keys and by its controls, each
/// there only while there is somewhere to go, and is called by the page it is
/// on. At either end it stays where it is.
#[beet_core::test]
fn steps_through_its_history() {
	let mut desk = Desk::new();
	let host = desk.host.host;
	desk.open(
		host,
		r#"
<Panes>
	<Pane history={entries:[
		{page:"notes", title:"notes"},
		{page:"plots", title:"plots"},
	]}>
		<PaneTabs/>
		<WithBack><button {PaneOp::Back}>earlier</button></WithBack>
		<WithForward><button {PaneOp::Forward}>later</button></WithForward>
	</Pane>
</Panes>
"#,
	);
	let mut shown = |keys: Option<KeyCode>| {
		if let Some(key) = keys {
			desk.chord(host, SHIFT_ALT, key);
		}
		let frame = desk.host.frame_plain();
		["notes", "plots", "earlier", "later"]
			.into_iter()
			.filter(|text| frame.contains(text))
			.collect::<Vec<_>>()
			.join(" ")
	};
	shown(None).xpect_eq("notes later");
	shown(Some(KeyCode::PageUp)).xpect_eq("notes later");
	shown(Some(KeyCode::PageDown)).xpect_eq("plots earlier");
	shown(Some(KeyCode::PageDown)).xpect_eq("plots earlier");
	shown(Some(KeyCode::PageUp)).xpect_eq("notes later");
}

/// A pane that has gone past a subject still here is kept as it is closed, and
/// one whose subject is gone goes with it.
#[beet_core::test]
fn keeps_what_has_a_subject_behind() {
	let mut desk = Desk::new();
	let host = desk.host.host;
	desk.open(host, DESK);
	let notes = pane(&mut desk, host, "notes");
	let container = desk.world().get::<ChildOf>(notes).unwrap().parent();
	let panes = ["pages/echo", "pages/nobody"].map(|page| {
		let mut history = History::new(PaneEntry {
			page: page.into(),
			..default()
		});
		history.push(PaneEntry {
			page: "notes".into(),
			..default()
		});
		desk.world()
			.spawn((ChildOf(container), Pane {
				column: 3,
				history,
				..default()
			}))
			.id()
	});
	desk.settle();
	for entity in panes {
		desk.world().trigger(ArrangePane {
			entity,
			op: PaneOp::Close,
		});
		desk.settle();
	}
	panes
		.map(|pane| desk.world().get::<Pane>(pane).map(|pane| pane.closed))
		.xpect_eq([Some(true), None]);
}

/// A pane closed while its page is still built is kept while something was
/// started for it, whose view may yet come, and any other is gone.
#[beet_core::test]
fn keeps_what_closes_while_loading() {
	let mut desk = Desk::new();
	let host = desk.host.host;
	desk.open(host, DESK);
	let panes = [None, Some("clock")].map(|opener| {
		let body = desk.world().spawn(Loading::InFlight).id();
		let notes = pane(&mut desk, host, "notes");
		let container = desk.world().get::<ChildOf>(notes).unwrap().parent();
		desk.world()
			.spawn((ChildOf(container), Pane {
				column: 3,
				history: History::new(PaneEntry {
					page: "clock/3l".into(),
					title: "opened".into(),
					opener: opener.map(SmolStr::from),
				}),
				..default()
			}))
			.add_child(body)
			.id()
	});
	desk.settle();
	for entity in panes {
		desk.world().trigger(ArrangePane {
			entity,
			op: PaneOp::Close,
		});
	}
	desk.settle();
	panes
		.map(|pane| desk.world().get::<Pane>(pane).map(|pane| pane.closed))
		.xpect_eq([None, Some(true)]);
}

/// A pane opened on a private subject takes its lease in the frame it opens,
/// which may be the last until its user types.
#[beet_core::test]
fn a_pane_opened_takes_a_private_subjects_lease() {
	let mut desk = Desk::new();
	let [surface, _] = desk.surfaces();
	let echo = desk.echo;
	desk.world().entity_mut(echo).insert(PrivateSubject);
	desk.host.app.add_systems(
		Update,
		move |world: &mut World, mut has_opened: Local<bool>| -> Result {
			if core::mem::replace(&mut *has_opened, true) {
				return OK;
			}
			let body = BsxParser::body(world, DESK)?;
			world.spawn(ChildOf(surface)).insert_template(body)?;
			let pane = world
				.query::<(Entity, &Pane)>()
				.iter(world)
				.find(|(_, pane)| pane.title == "echo")
				.unwrap()
				.0;
			world.entity_mut(pane).insert(FocusPane);
			OK
		},
	);
	desk.host.step();
	let view = desk.view(surface, echo);
	desk.world()
		.entity(view)
		.xmap(|view| {
			(view.contains::<Focus>(), view.contains::<LeaseHolderOf>())
		})
		.xpect_eq((true, true));
}

/// REGRESSION: a key pressed as the pane the one before went to still loads was
/// asked of the pane being left.
#[beet_core::test]
fn a_key_acts_on_the_pane_the_last_went_to() {
	let mut desk = Desk::new();
	for surface in desk.surfaces() {
		desk.open(surface, DESK);
		let pattern = pane(&mut desk, surface, "pattern");
		desk.world().entity_mut(pattern).insert(Loading::InFlight);
		desk.chord(surface, ALT, KeyCode::ArrowRight);
		arrangement(&mut desk, surface).xpect_eq("echo pattern notes");
		desk.chord(surface, ALT, KeyCode::ArrowRight);
		arrangement(&mut desk, surface).xpect_eq("echo pattern *notes");
	}
}

/// A pane still loading as its user goes elsewhere never takes them back.
#[beet_core::test]
fn a_pane_that_loads_late_leaves_its_user_be() {
	let mut desk = Desk::new();
	for surface in desk.surfaces() {
		desk.open(surface, DESK);
		let [echo, notes] =
			["echo", "notes"].map(|title| pane(&mut desk, surface, title));
		desk.world()
			.entity_mut(notes)
			.insert((Loading::InFlight, FocusPane));
		desk.settle();
		arrangement(&mut desk, surface).xpect_eq("echo pattern notes");
		desk.world().trigger(ArrangePane {
			entity: echo,
			op: PaneOp::Show,
		});
		desk.settle();
		desk.world().entity_mut(notes).remove::<Loading>();
		desk.settle();
		arrangement(&mut desk, surface).xpect_eq("*echo pattern notes");
	}
}

/// A rule on the panes alone remaps a key: a terminal in one is no longer kept
/// from the old and never hears the new, and the page listing them says so.
#[beet_core::test]
fn remaps_a_key_once() {
	let mut desk = Desk::new();
	let host = desk.host.host;
	desk.world()
		.global_mut()
		.get_or_init::<RuleSet>()
		.insert_rule(Rule::class("panes").with_value(
			ClosePane,
			ControlBinding::new("KeyQ").with_held(vec!["Alt".into()]),
		));
	desk.open(host, DESK);
	desk.chord(host, ALT, KeyCode::ArrowRight);
	arrangement(&mut desk, host).xpect_eq("echo *pattern notes");
	desk.listen();
	desk.chord(host, ALT, KeyCode::KeyW);
	desk.heard_keys()
		.iter()
		.any(|(key, ..)| *key == KeyCode::KeyW)
		.xpect_true();
	arrangement(&mut desk, host).xpect_eq("echo *pattern notes");
	desk.chord(host, ALT, KeyCode::KeyQ);
	arrangement(&mut desk, host).xpect_eq("*echo notes");
	desk.heard_keys()
		.iter()
		.any(|(key, ..)| *key == KeyCode::KeyQ)
		.xpect_false();

	let page = desk.open(host, "<PaneKeys/>");
	HtmlRenderer::new()
		.render(&mut RenderContext::new(
			desk.world(),
			page,
			&RequestParts::default(),
		))
		.unwrap()
		.to_string()
		.xpect_contains("<td>Alt+Q</td><td>Closes a pane")
		.xpect_contains("<td>Alt+O</td><td>Goes to what may be opened.</td>")
		.xnot()
		.xpect_contains("<td>Alt+W</td>");
}
