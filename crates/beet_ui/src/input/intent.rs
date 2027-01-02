//! [`Intent`], a semantic input: a token whose value is a [`Binding`],
//! declared by [`intent!`](crate::intent) and claimed by an element as it
//! declares a style property, ie `bx:token:activate=$token:PrimaryInput`.
use crate::prelude::*;
use beet_core::prelude::*;

/// A semantic input, the user's intent as against the control that signals
/// it, ie [`Activate`]: a token whose value is a [`Binding`], claimed by the
/// elements a cascade declares it on.
///
/// Declared by [`intent!`](crate::intent), which names it in markup and
/// installs it by type, `app.install_types::<Activate>()`. Its effect is an
/// observer of the [`IntentEdge`] its claims fire.
pub trait Intent:
	'static + Send + Sync + Default + TypePath + TypedToken<Value = Binding>
{
	/// The name markup declares the intent by, ie `activate`.
	const NAME: &'static str;
}

/// Declares an [`Intent`]: a non-inherited token of [`Binding`], named
/// in markup by `$name`, writing no css.
///
/// ```
/// # use beet_ui::prelude::*;
/// # use beet_core::prelude::*;
/// beet_ui::intent!(
/// 	/// Jumps the player.
/// 	Jump,
/// 	"jump"
/// );
/// App::new().install_types::<Jump>();
/// ```
#[macro_export]
macro_rules! intent {
	(
		$(#[$meta:meta])*
		$new_ty:ident,
		$name:literal
	) => {
		$crate::token!(
			$(#[$meta])*
			$new_ty,
			$crate::prelude::Binding,
			$crate::prelude::TokenInheritance::NotInherited
		);
		impl $crate::prelude::Intent for $new_ty {
			const NAME: &'static str = $name;
		}
		impl ::beet_core::prelude::TypeInstaller for $new_ty {
			fn install(app: &mut ::beet_core::prelude::App) {
				$crate::prelude::Intents::install::<Self>(app);
			}
		}
	};
}

intent!(
	/// Activates the claiming element as a click does, firing
	/// [`PointerDown`] on a press and [`PointerUp`] on its release, the
	/// control standing in as the pointer.
	Activate,
	"activate"
);
intent!(
	/// Moves [`Focus`] to the next focusable of the claimant's surface.
	FocusNext,
	"focus-next"
);
intent!(
	/// Moves [`Focus`] to the previous focusable of the claimant's surface.
	FocusPrevious,
	"focus-previous"
);
intent!(
	/// Leaves or puts back what is being done on the claimant's surface: an
	/// open select closes, a table cell being typed in holds what it did.
	Dismiss,
	"dismiss"
);

token!(
	/// The binding a document's primary action aliases,
	/// `bx:token:activate=$token:PrimaryInput`: a keyboard's `Enter`, a
	/// stick's front button. A board with no such control binds none, ie one
	/// that is touched, and what claims it there waits for a press.
	PrimaryInput,
	Binding
);
token!(
	/// The binding a document's secondary action aliases,
	/// `bx:token:activate=$token:SecondaryInput`: a keyboard's
	/// `Shift+Enter`, a stick's side button.
	SecondaryInput,
	Binding
);

impl PrimaryInput {
	/// The rule of a surface whose focus is walked by its controls: the focused
	/// element activates on [`PrimaryInput`].
	pub fn activates_focused() -> Rule {
		Rule::new()
			.with_selector(Selector::state(ElementState::Focused))
			.with_origin(RuleOrigin::UserAgent)
			.with_token(Activate, PrimaryInput)
			.expect("both tokens hold a binding")
	}

	/// The keyboard's rule of a focused element that is pressed rather than
	/// typed in or followed, a button, a box, a radio or a disclosure's
	/// summary: `Space` presses it as `Enter` does, as in a browser.
	pub fn pressed_by_space() -> Rule {
		let input = |kind: &str| {
			Selector::AllOf(vec![
				Selector::tag("input"),
				Selector::attribute("type", Some(kind.into())),
			])
		};
		Rule::new()
			.with_selector(Selector::AllOf(vec![
				Selector::AnyOf(vec![
					Selector::tag("button"),
					Selector::tag("summary"),
					input("checkbox"),
					input("radio"),
					input("submit"),
				]),
				Selector::state(ElementState::Focused),
			]))
			.with_origin(RuleOrigin::UserAgent)
			.with_value(
				PrimaryInput,
				Binding::new(["Enter", "Space"].map(ControlBinding::new)),
			)
	}
}

impl TypeInstaller for PrimaryInput {
	fn install(app: &mut App) {
		Intents::install_binding::<Self>(app, "PrimaryInput");
	}
}
impl TypeInstaller for SecondaryInput {
	fn install(app: &mut App) {
		Intents::install_binding::<Self>(app, "SecondaryInput");
	}
}

/// A style shows with no runtime at all. An [`Activate`] is a click made by a
/// key, which a page makes itself ([`PreBoot`]), and any other [`Intent`] a full
/// runtime's.
impl NeedsRuntime for InlineTokens {
	fn need(&self) -> RuntimeNeed {
		let activate: Token = Activate.into();
		self.declarations
			.iter()
			.filter(|(_, value)| value.schema() == activate.schema())
			.map(|(key, _)| match key == activate.key() {
				true => RuntimeNeed::thin(BootPolicy::Immediate),
				false => RuntimeNeed::full(BootPolicy::Immediate),
			})
			.fold(RuntimeNeed::NEVER, RuntimeNeed::union)
	}
}

/// Fired on the element whose claim won a control's edge, `pressed` on the
/// press and not on its release, which follows the press to the same
/// element however the claims move between.
#[derive(Debug, Clone, EntityEvent)]
pub struct IntentEdge {
	/// The claiming element.
	#[event_target]
	pub entity: Entity,
	/// The intent the claim declares.
	pub intent: TokenKey,
	/// The control whose edge it is.
	pub control: Entity,
	/// Whether the control was pressed, else released.
	pub pressed: bool,
}

impl IntentEdge {
	/// Whether this edge is of the intent `T`.
	pub fn is<T: Intent>(&self) -> bool { self.intent == TokenKey::of::<T>() }
}

/// Every installed [`Intent`], the tokens the claims resolve.
#[derive(Debug, Default, Clone, Resource)]
pub struct Intents(Vec<Token>);

impl Intents {
	/// The intent tokens.
	pub fn iter(&self) -> impl Iterator<Item = &Token> { self.0.iter() }

	/// Installs the intent `T`: its token among those the claims resolve,
	/// its name in markup, and no css.
	pub fn install<T: Intent>(app: &mut App) {
		let token: Token = T::default().into();
		let mut intents = app.world_mut().get_resource_or_init::<Self>();
		if intents.0.contains(&token) {
			return;
		}
		intents.0.push(token.clone());
		Self::install_value_type(app, token.key().clone());
		#[cfg(feature = "scene")]
		app.install(
			crate::style::TokenNames::default()
				.with_property(T::NAME, crate::style::TokenResolver::of::<T>()),
		);
	}

	/// Installs the binding token `T`, the target of a `$token:<name>`
	/// alias, writing no css.
	pub fn install_binding<T>(app: &mut App, name: &'static str)
	where
		T: 'static + Default + TypedToken<Value = Binding>,
	{
		let token: Token = T::default().into();
		Self::install_value_type(app, token.key().clone());
		#[cfg(feature = "scene")]
		app.install(
			crate::style::TokenNames::default().with_token(name, token),
		);
		#[cfg(not(feature = "scene"))]
		let _ = name;
	}

	/// Registers [`Binding`] and its spelling, and the token keyed `key`
	/// as writing no css.
	fn install_value_type(app: &mut App, key: TokenKey) {
		app.register_type::<Binding>();
		Binding::register_literal();
		#[cfg(feature = "style")]
		{
			let mut map = app
				.world_mut()
				.get_resource_or_init::<crate::style::CssTokenMap>();
			let taken = core::mem::take(&mut *map);
			*map = taken.insert_keyed(key, NoCss);
		}
		#[cfg(not(feature = "style"))]
		let _ = key;
	}
}

/// The css of a token no stylesheet holds, an input's: none.
#[cfg(feature = "style")]
struct NoCss;

#[cfg(feature = "style")]
impl crate::style::AsCssRule for NoCss {
	fn as_css_rule(
		&self,
		_value: &TokenValue,
	) -> Result<crate::style::CssRule> {
		Ok(default())
	}
}

/// Observer: an [`Activate`] edge activates its element through the click
/// path, a [`PointerDown`] on the press and a [`PointerUp`] on the release.
///
/// So a claimed `<button>` runs its `bx:event:click` script and an `<a>`
/// navigates, with no wiring of its own.
///
/// An [`EditableCell`] is typed in rather than activated: the key ends its
/// line, as [`CellEditPlugin`] has it. Nor is one the focus was just moved to
/// for its user, whose key is likely the one still held ([`FocusArrival`]).
pub(super) fn activate_on_edge(
	ev: On<IntentEdge>,
	cells: Query<(), With<EditableCell>>,
	mut arrivals: Query<&mut FocusArrival>,
	mut commands: Commands,
) {
	if !ev.is::<Activate>()
		|| cells.contains(ev.entity)
		|| arrivals
			.get_mut(ev.entity)
			.is_ok_and(|mut arrival| arrival.takes(ev.pressed))
	{
		return;
	}
	let mut target = commands.entity(ev.entity);
	match ev.pressed {
		true => target.trigger(PointerDown::new(ev.control)),
		false => target.trigger(PointerUp::new(ev.control)),
	};
}

/// Installs the built-in intents and binding tokens, their names in markup
/// and their value's spelling, and no behavior, so any styled document
/// declaring a claim is read, a page rendered to be served included.
#[derive(Default)]
pub struct IntentTokensPlugin;

impl Plugin for IntentTokensPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(
			TokenPlugin,
			Activate,
			FocusNext,
			FocusPrevious,
			Dismiss,
			PrimaryInput,
			SecondaryInput,
		)>();
	}
}

/// Registers the input model: the built-in intents and binding tokens,
/// [`Claims`] resolved in [`ResolveClaimsSet`], each [`ControlInput`] routed
/// to the claim winning it, and [`Activate`]'s effect.
///
/// Target-agnostic, so a board's driver, a keyboard or a touch screen, only
/// writes its controls. The bindings are the board's, its rules installed
/// by whatever declares it.
#[derive(Default)]
pub struct IntentPlugin;

impl Plugin for IntentPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<IntentTokensPlugin>()
			.register_type::<Control>()
			.register_type::<ControlState>()
			.register_type::<ControlOf>()
			.register_type::<Controls>()
			.register_type::<KeepsClaims>()
			.add_observer(super::control::route_control_input)
			.add_observer(activate_on_edge)
			.add_systems(
				PreUpdate,
				super::claims::resolve_claims.in_set(ResolveClaimsSet),
			);
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The elements activated, in order.
	#[derive(Debug, Default, Resource)]
	struct Activated(Vec<Entity>);

	/// A two button board: `ButtonA` steps focus, the focused element
	/// activates on `ButtonB` through [`PrimaryInput`], and `ButtonC` is
	/// [`SecondaryInput`].
	fn board() -> App {
		let mut app = App::new();
		app.add_plugins(FocusPlugin).init_resource::<Activated>();
		let mut rule_set =
			app.world_mut().global_mut().get_or_init::<RuleSet>();
		rule_set.default_rule_mut().push_declarations(
			Rule::new()
				.with_value(FocusNext, ControlBinding::new("ButtonA"))
				.with_value(FocusPrevious, Binding::default())
				.with_value(PrimaryInput, ControlBinding::new("ButtonB"))
				.with_value(SecondaryInput, ControlBinding::new("ButtonC")),
		);
		rule_set.extend_rules([PrimaryInput::activates_focused()]);
		app.add_observer(
			|ev: On<PointerUp>, mut activated: ResMut<Activated>| {
				// once, at the activated element, not each ancestor it reaches
				if ev.event_target() == ev.original_event_target() {
					activated.0.push(ev.event_target());
				}
			},
		);
		app
	}

	/// A page on a fresh surface holding `children`, returning the surface.
	fn page(app: &mut App, children: &[Entity]) -> Entity {
		let window = app.world_mut().spawn_empty().id();
		page_on(app, window, children);
		window
	}

	/// A page on `window` holding `children`.
	fn page_on(app: &mut App, window: Entity, children: &[Entity]) {
		app.world_mut()
			.spawn(SurfaceRef(window))
			.add_children(children);
		app.update();
	}

	fn button(app: &mut App) -> Entity {
		app.world_mut().spawn(Element::new("button")).id()
	}

	/// A button claiming [`Activate`] on `value` in its own declarations.
	fn claiming(app: &mut App, value: impl Into<TokenValue>) -> Entity {
		let tokens = InlineTokens::default().with(Activate, value).unwrap();
		app.world_mut().spawn((Element::new("button"), tokens)).id()
	}

	/// Presses and releases the control `name` of `window`, then settles. A
	/// control no claim names is no entity, and its press reaches nothing.
	fn press(app: &mut App, window: Entity, name: &str) {
		let Some(control) = app
			.world_mut()
			.query::<(Entity, &Control, &ControlOf)>()
			.iter(app.world())
			.find(|(_, control, surface)| {
				surface.0 == window && control.name().as_str() == name
			})
			.map(|(entity, ..)| entity)
		else {
			app.update();
			return;
		};
		app.world_mut().trigger(ControlInput::new(control, 1.));
		app.world_mut().trigger(ControlInput::new(control, 0.));
		app.update();
	}

	/// Takes the elements activated since the last call.
	fn activated(app: &mut App) -> Vec<Entity> {
		core::mem::take(&mut app.world_mut().resource_mut::<Activated>().0)
	}

	fn binding(name: &str) -> TokenValue {
		TokenValue::value(Binding::parse(name).unwrap()).unwrap()
	}

	#[beet_core::test]
	fn a_claim_activates_its_element_alone() {
		let mut app = board();
		let claimed = claiming(&mut app, binding("ButtonC"));
		let other = button(&mut app);
		let window = page(&mut app, &[claimed, other]);
		// focus elsewhere, the claim still wins its control
		app.world_mut().entity_mut(other).insert(Focus);
		app.update();
		press(&mut app, window, "ButtonC");
		activated(&mut app).xpect_eq(vec![claimed]);
		// activating focuses as a click does, so focus the other again,
		// whose own claim is the focused element's
		app.world_mut().entity_mut(other).insert(Focus);
		app.update();
		press(&mut app, window, "ButtonB");
		activated(&mut app).xpect_eq(vec![other]);
	}

	/// A scope's rule set rebinding [`PrimaryInput`] rebinds it for the
	/// claims inside the scope and no other.
	#[beet_core::test]
	fn a_scope_rebinds_inside_itself() {
		let mut app = board();
		let inside = claiming(&mut app, PrimaryInput);
		let outside = claiming(&mut app, PrimaryInput);
		let scope =
			app.world_mut()
				.spawn((
					Element::new("div"),
					RuleSet::new(Rule::new().with_value(
						PrimaryInput,
						ControlBinding::new("ButtonC"),
					)),
				))
				.add_child(inside)
				.id();
		let window = page(&mut app, &[scope, outside]);
		press(&mut app, window, "ButtonC");
		activated(&mut app).xpect_eq(vec![inside]);
		press(&mut app, window, "ButtonB");
		activated(&mut app).xpect_eq(vec![outside]);
	}

	/// A selector is a context too: a class rebinding [`PrimaryInput`]
	/// rebinds what its subtree inherits.
	#[beet_core::test]
	fn a_selector_rebinds_its_subtree() {
		let mut app = board();
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules([Rule::class("game")
				.with_value(PrimaryInput, ControlBinding::new("ButtonC"))]);
		let inside = claiming(&mut app, PrimaryInput);
		let outside = claiming(&mut app, PrimaryInput);
		let game = app
			.world_mut()
			.spawn((Element::new("div"), Classes::new(["game"])))
			.add_child(inside)
			.id();
		let window = page(&mut app, &[game, outside]);
		press(&mut app, window, "ButtonC");
		activated(&mut app).xpect_eq(vec![inside]);
		press(&mut app, window, "ButtonB");
		activated(&mut app).xpect_eq(vec![outside]);
	}

	/// A user's rule outranks the document's own declaration.
	#[beet_core::test]
	fn a_remap_wins_over_the_document() {
		let mut app = board();
		let claimed = claiming(&mut app, binding("ButtonB"));
		let window = app
			.world_mut()
			.spawn(
				UserDefaults::default().with_rule(
					Rule::tag("button")
						.with_value(Activate, ControlBinding::new("ButtonC")),
				),
			)
			.id();
		page_on(&mut app, window, &[claimed]);
		press(&mut app, window, "ButtonB");
		activated(&mut app).xpect_eq(Vec::<Entity>::new());
		press(&mut app, window, "ButtonC");
		activated(&mut app).xpect_eq(vec![claimed]);
	}

	/// With no claim in the document, one button walks focus and the
	/// other activates the focused element.
	#[beet_core::test]
	fn two_buttons_walk_focus_and_activate() {
		let mut app = board();
		let first = button(&mut app);
		let second = button(&mut app);
		let window = page(&mut app, &[first, second]);
		let is_focused = |app: &App, entity: Entity| {
			app.world().entity(entity).contains::<Focus>()
		};

		press(&mut app, window, "ButtonA");
		is_focused(&app, first).xpect_true();
		press(&mut app, window, "ButtonB");
		activated(&mut app).xpect_eq(vec![first]);
		press(&mut app, window, "ButtonA");
		is_focused(&app, second).xpect_true();
		press(&mut app, window, "ButtonB");
		activated(&mut app).xpect_eq(vec![second]);
	}

	/// A press captured by its claim releases there, though the claim
	/// moved between.
	#[beet_core::test]
	fn a_release_follows_its_press() {
		let mut app = board();
		let first = button(&mut app);
		let second = button(&mut app);
		page(&mut app, &[first, second]);
		app.world_mut().entity_mut(first).insert(Focus);
		app.update();
		let control = app
			.world_mut()
			.query::<(Entity, &Control)>()
			.iter(app.world())
			.find(|(_, control)| control.name().as_str() == "ButtonB")
			.map(|(entity, _)| entity)
			.unwrap();
		app.world_mut().trigger(ControlInput::new(control, 1.));
		app.world_mut().entity_mut(second).insert(Focus);
		app.update();
		app.world_mut().trigger(ControlInput::new(control, 0.));
		app.update();
		activated(&mut app).xpect_eq(vec![first]);
	}

	/// An element claiming an intent needs what answers its key, where one
	/// that is styled alone needs nothing.
	#[beet_core::test]
	fn an_intent_needs_what_answers_its_key() {
		InlineTokens::default()
			.with(
				style::properties::BackgroundColor,
				style::material::colors::Primary,
			)
			.unwrap()
			.need()
			.xpect_eq(RuntimeNeed::NEVER);
		InlineTokens::default()
			.with(Activate, PrimaryInput)
			.unwrap()
			.need()
			.xpect_eq(RuntimeNeed::thin(BootPolicy::Immediate));
		InlineTokens::default()
			.with(FocusNext, PrimaryInput)
			.unwrap()
			.need()
			.xpect_eq(RuntimeNeed::full(BootPolicy::Immediate));
	}
}
