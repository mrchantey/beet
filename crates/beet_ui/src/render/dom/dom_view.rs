//! A view of cells in the document: its subject's [`CellGrid`] painted as rows
//! of text, and its user's keys, pastes, pointer and box handed on as every
//! other surface's are.
//!
//! What a view paints is in a shadow root of its element, so the page's rules
//! never reach a cell and the element's own children are the page's still,
//! shown while the subject is gone.
use super::*;
use crate::input::paste_inputs;
use crate::prelude::*;
use crate::style::*;
use beet_core::exports::SendWrapper;
use beet_core::prelude::*;
use bevy::ecs::change_detection::Tick;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyCode;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::keyboard::NativeKey;
use bevy::input::keyboard::NativeKeyCode;
use bevy::input::mouse::MouseButton;
use bevy::input::mouse::MouseScrollUnit;
use bevy::math::UVec2;
use bevy::math::Vec2;
use bevy::reflect::enums::DynamicEnum;
use bevy::reflect::enums::DynamicVariant;
use core::cell::Cell as Shared;
use core::cell::RefCell;
use core::fmt::Write;
use std::collections::VecDeque;
use std::rc::Rc;
use wasm_bindgen::JsCast;

/// Paints each [`View`]'s [`CellGrid`] into its element and hands its user's
/// input to it, installed by [`DomInputPlugin`].
///
/// - **Keys** are the subject's while the view holds its lease and has the
///   document's focus, the browser's own action prevented: a tab's `Ctrl+R` is
///   the program's there. The browser keeps every chord of its `Meta` key, the
///   two it pastes by, `Ctrl+Shift+V` and `Shift+Insert`, and those it gives
///   no page, ie `Ctrl+W`. [`LeaveView`] takes the document's focus off.
/// - **Text** an input method composes, or a phone's keyboard types, is the
///   text of one key.
/// - **The pointer** is placed by the size of a cell, and a wheel is the
///   page's once a view has no room its way ([`ViewScrollRoom`]).
/// - **The size offered** is what of the element's content box a cell fits
///   into, so an element as tall as its content offers that height back.
#[derive(Default)]
pub(super) struct DomViewPlugin;

impl Plugin for DomViewPlugin {
	fn build(&self, app: &mut App) {
		app
			// what a drag did to the view is there before the click ending it
			.add_systems(First, drain_views.before(drain_dom_input))
			.add_systems(
				PostUpdate,
				(
					(
						paint_views,
						write_view_states,
						tell_views,
						offer_dom_sizes,
					)
						.chain()
						.after(DomRenderSet)
						// a browser takes the focus from an element that gains
						// a shadow tree to pass it on to
						.before(DomInputReadySet),
					blur_left_views.in_set(DomInputReadySet),
				),
			);
	}
}

/// What a [`View`] painted into its element.
#[derive(Component)]
struct DomView(SendWrapper<ViewNodes>);

/// The nodes of a view and what listens on them.
struct ViewNodes {
	/// The view's own element.
	host: web_sys::Element,
	/// The rows, shown with a subject.
	screen: web_sys::HtmlElement,
	/// Where the element's own children show.
	slot: web_sys::HtmlElement,
	/// Takes the document's focus, what an input method composes and what the
	/// browser pastes, at the cursor and never seen.
	input: web_sys::HtmlTextAreaElement,
	/// Text of a known width, a cell measured by it.
	probe: web_sys::HtmlElement,
	/// Each row and what it shows.
	rows: Vec<(web_sys::HtmlElement, Vec<CellRun>)>,
	/// The grid shown and when it last changed, `None` with nothing shown.
	painted: Option<(Entity, Tick)>,
	/// A cell in css pixels, zero before it is measured.
	cell: Vec2,
	/// What the listeners decide by.
	told: Rc<ViewTold>,
	events: HtmlEventListener,
	/// The keys the subject was told are down.
	pressed: Vec<KeyboardInput>,
	/// Told as the box, or a cell in it, changes size.
	_resizes: [ResizeListener; 2],
}

/// What a view's listeners know of it within the browser's own dispatch, the
/// one place an event's default is prevented.
#[derive(Default)]
struct ViewTold {
	/// Whether its keys are its subject's.
	is_typed_in: Shared<bool>,
	/// How far a wheel scrolls it with no lease.
	scroll_room: Shared<ViewScrollRoom>,
	/// Whether an input method is composing.
	is_composing: Shared<bool>,
	/// Each paste yet to be handed on, a clipboard being read only as it is
	/// pasted.
	pastes: RefCell<VecDeque<String>>,
	/// The element's content box in css pixels.
	content: Shared<Vec2>,
	/// Whether a cell is to be measured again.
	is_unmeasured: Shared<bool>,
}

/// The style of what a view paints. The page's own rules for the element win
/// over `:host`'s, so a view is set in whatever face and size its page says.
const VIEW_CSS: &str = "
:host {
	display: block;
	position: relative;
	overflow: hidden;
	min-width: 0;
	min-height: 0;
	font-family: ui-monospace, 'Cascadia Mono', 'DejaVu Sans Mono', Menlo, Consolas, monospace;
}
.frame { position: relative; }
.screen {
	width: max-content;
	cursor: text;
	font-kerning: none;
	font-variant-ligatures: none;
	letter-spacing: 0;
	text-align: left;
	white-space: pre;
	user-select: none;
	-webkit-user-select: none;
}
.row { height: var(--row); line-height: var(--row); }
.row span { display: inline-block; height: var(--row); vertical-align: top; }
.row a { color: inherit; }
.wide { overflow: hidden; }
.blink { animation: blink 1s steps(2, jump-none) infinite; }
@keyframes blink { to { color: transparent; } }
@media (prefers-reduced-motion: reduce) { .blink { animation: none; } }
.probe { position: absolute; visibility: hidden; line-height: normal; }
.input {
	position: absolute;
	width: 1ch;
	height: var(--row);
	padding: 0;
	border: 0;
	margin: 0;
	outline: 0;
	resize: none;
	overflow: hidden;
	font: inherit;
	line-height: var(--row);
	white-space: pre;
	pointer-events: none;
	opacity: 0;
}
.input.composing { width: 50%; opacity: 1; background: Canvas; color: CanvasText; }
[hidden] { display: none; }
";

/// The characters a cell's width is measured over.
const PROBED: usize = 64;

/// Neighboring cells of a row that look alike.
#[derive(Debug, Clone, PartialEq)]
struct CellRun {
	/// The first cell, whose look is the run's.
	look: Cell,
	is_swapped: bool,
	text: String,
	columns: u32,
	/// Whether it is given its columns, being in a face of its own width as
	/// any glyph past ascii may be, rather than as wide as its text.
	is_fixed: bool,
}

impl CellRun {
	/// The runs of each row of `grid`, what is blank after a row's last left
	/// out for the view's own background to show.
	fn rows(grid: &CellGrid) -> Vec<Vec<Self>> {
		let size = grid.size();
		let mut rows = vec![Vec::<Self>::new(); size.y as usize];
		let mut end = vec![0; size.y as usize];
		for (index, cell, is_swapped) in grid.shown() {
			let row = index as u32 / size.x.max(1);
			let column = index as u32 % size.x.max(1);
			let (runs, end) = (&mut rows[row as usize], &mut end[row as usize]);
			// what was left out before it is a space of no color
			if *end < column {
				let gap = (column - *end) as usize;
				Self::push(runs, Cell::BLANK, false, &" ".repeat(gap), gap);
			}
			*end = column + 1;
			if cell.is_wide_continuation() {
				if let Some(last) = runs.last_mut() {
					last.columns += 1;
				}
				continue;
			}
			let look = Cell {
				symbol: None,
				entity: None,
				..cell.clone()
			};
			Self::push(runs, look, is_swapped, cell.symbol_str(), 1);
		}
		rows
	}

	/// Adds `text` to the last of `runs` where it looks alike.
	fn push(
		runs: &mut Vec<Self>,
		look: Cell,
		is_swapped: bool,
		text: &str,
		columns: usize,
	) {
		let columns = columns as u32;
		let is_fixed = !text.is_ascii();
		match runs.last_mut().filter(|last| {
			!is_fixed
				&& !last.is_fixed
				&& last.is_swapped == is_swapped
				&& last.look == look
		}) {
			Some(last) => {
				last.text.push_str(text);
				last.columns += columns;
			}
			None => runs.push(Self {
				look,
				is_swapped,
				text: text.into(),
				columns,
				is_fixed,
			}),
		}
	}

	/// Its declarations.
	fn css(&self) -> Result<String> {
		let style = &self.look.style;
		let color = |color: Option<Color>| -> Result<Option<String>> {
			color
				.map(|color| {
					color.as_css_value().map(|value| value.to_string())
				})
				.transpose()
		};
		let (mut foreground, mut background) =
			(color(style.foreground)?, color(style.background)?);
		if self.is_swapped {
			(foreground, background) = (
				Some(background.unwrap_or("Canvas".into())),
				Some(foreground.unwrap_or("CanvasText".into())),
			);
		}
		let mut css = String::new();
		if let Some(foreground) = foreground {
			write!(css, "color:{foreground};")?;
		}
		if let Some(background) = background {
			write!(css, "background:{background};")?;
		}
		if self.is_fixed {
			write!(css, "width:calc(var(--column) * {});", self.columns)?;
		}
		if style.font_weight != FontWeight::Normal {
			let weight = style.font_weight.as_css_value()?.to_string();
			write!(css, "font-weight:{weight};")?;
		}
		if style.font_style != FontStyle::Normal {
			let slant = style.font_style.as_css_value()?.to_string();
			write!(css, "font-style:{slant};")?;
		}
		if style.decoration_line != DecorationLine::DEFAULT {
			let line = style.decoration_line.as_css_value()?.to_string();
			let shape = style.decoration_style.as_css_value()?.to_string();
			let color = color(style.decoration_color)?.unwrap_or_default();
			write!(css, "text-decoration:{line} {shape} {color};")?;
		}
		css.xok()
	}

	/// The node showing it: its text alone where it has no look of its own.
	fn node(&self) -> Result<web_sys::Node> {
		let is_hidden = self.look.style.visibility != Visibility::Visible
			&& !self.is_swapped;
		let text = match is_hidden {
			true => " ".repeat(self.columns as usize),
			false => self.text.clone(),
		};
		let text = document_ext::document().create_text_node(&text);
		let css = self.css()?;
		// what a program links to is a stranger's, and a page of its own
		let link = self.look.link.as_deref().filter(|link| {
			link.starts_with("https://") || link.starts_with("http://")
		});
		let content: web_sys::Node = match link {
			Some(link) => {
				let anchor = create("a")?;
				for (name, value) in [
					("href", link),
					("target", "_blank"),
					("rel", "noopener noreferrer"),
					("tabindex", "-1"),
					("draggable", "false"),
				] {
					anchor.set_attribute(name, value).map_jserr()?;
				}
				anchor.append_child(&text).map_jserr()?;
				anchor.into()
			}
			None => text.into(),
		};
		let is_blinking = self.look.style.blink != BlinkStyle::None;
		if css.is_empty() && !is_blinking {
			return content.xok();
		}
		let span = create("span")?;
		// by the object model, which no content policy refuses
		span.style().set_css_text(&css);
		let classes = [(self.is_fixed, "wide"), (is_blinking, "blink")]
			.into_iter()
			.filter_map(|(is_one, class)| is_one.then_some(class))
			.collect::<Vec<_>>();
		if !classes.is_empty() {
			span.set_class_name(&classes.join(" "));
		}
		span.append_child(&content).map_jserr()?;
		span.unchecked_into::<web_sys::Node>().xok()
	}
}

/// A new element of `tag`.
fn create(tag: &str) -> Result<web_sys::HtmlElement> {
	document_ext::document()
		.create_element(tag)
		.map_jserr()?
		.unchecked_into::<web_sys::HtmlElement>()
		.xok()
}

impl ViewNodes {
	/// Paints an empty screen into `host`, whose own children show until it has
	/// something to.
	fn new(host: &web_sys::Element) -> Result<Self> {
		// an element another view painted has one, which none is without
		let root = match host.shadow_root() {
			Some(root) => {
				root.set_text_content(None);
				root
			}
			None => {
				let init =
					web_sys::ShadowRootInit::new(web_sys::ShadowRootMode::Open);
				// which web-sys has no setter for
				js_sys::Reflect::set(
					&init,
					&"delegatesFocus".into(),
					&true.into(),
				)
				.map_jserr()?;
				host.attach_shadow(&init).map_jserr()?
			}
		};
		// a negative one would keep every step of focus out of it
		if !host.has_attribute("tabindex") {
			host.set_attribute("tabindex", "0").map_jserr()?;
		}
		let style = create("style")?;
		style.set_text_content(Some(VIEW_CSS));
		let screen = create("div")?;
		screen.set_class_name("screen");
		screen.set_hidden(true);
		let probe = create("span")?;
		probe.set_class_name("probe");
		probe.set_attribute("aria-hidden", "true").map_jserr()?;
		probe.set_text_content(Some(&"0".repeat(PROBED)));
		let input = create("textarea")?
			.unchecked_into::<web_sys::HtmlTextAreaElement>();
		input.set_class_name("input");
		let label = host
			.get_attribute("aria-label")
			.unwrap_or_else(|| "Terminal input".into());
		for (name, value) in [
			("aria-label", label.as_str()),
			("autocapitalize", "off"),
			("autocomplete", "off"),
			("autocorrect", "off"),
			("spellcheck", "false"),
			("rows", "1"),
		] {
			input.set_attribute(name, value).map_jserr()?;
		}
		let slot = create("slot")?;
		// the input shows beside the screen, so focus stays as a subject goes
		let frame = create("div")?;
		frame.set_class_name("frame");
		for node in [screen.as_ref(), input.as_ref()] {
			frame.append_child(node).map_jserr()?;
		}
		for node in [&style, &frame, &probe, &slot] {
			root.append_child(node).map_jserr()?;
		}

		let told = Rc::<ViewTold>::default();
		let resizes = [
			ResizeListener::new(host, {
				let told = told.clone();
				move |entry| {
					let content = entry.content_rect();
					told.content.set(Vec2::new(
						content.width() as f32,
						content.height() as f32,
					));
				}
			}),
			ResizeListener::new(&probe, {
				let told = told.clone();
				move |_| told.is_unmeasured.set(true)
			}),
		];
		Self {
			host: host.clone(),
			events: ViewTold::listen(&told, &screen, &input),
			screen,
			slot,
			input,
			probe,
			rows: default(),
			painted: None,
			cell: Vec2::ZERO,
			told,
			pressed: default(),
			_resizes: resizes,
		}
		.xok()
	}

	/// Measures a cell in the face and size it is set in, rows a whole number
	/// of pixels apart so a box drawn over several has no seams.
	fn measure(&mut self) -> Result {
		if !self.told.is_unmeasured.take() {
			return OK;
		}
		let probed = self.probe.get_bounding_client_rect();
		self.cell = Vec2::new(
			(probed.width() / PROBED as f64) as f32,
			probed.height().ceil() as f32,
		);
		for (name, size) in [("--column", self.cell.x), ("--row", self.cell.y)]
		{
			self.screen
				.style()
				.set_property(name, &format!("{size}px"))
				.map_jserr()?;
		}
		OK
	}

	/// Shows `grid`, touching only the rows that changed.
	fn show(&mut self, grid: &CellGrid) -> Result {
		let rows = CellRun::rows(grid);
		while self.rows.len() > rows.len() {
			if let Some((row, _)) = self.rows.pop() {
				row.remove();
			}
		}
		for (index, runs) in rows.into_iter().enumerate() {
			if index == self.rows.len() {
				let row = create("div")?;
				row.set_class_name("row");
				self.screen.append_child(&row).map_jserr()?;
				self.rows.push((row, default()));
			}
			let (row, shown) = &mut self.rows[index];
			if *shown == runs {
				continue;
			}
			row.set_text_content(None);
			for run in &runs {
				row.append_child(&run.node()?).map_jserr()?;
			}
			*shown = runs;
		}
		// as wide as its cells whatever they hold
		let width = format!("calc(var(--column) * {})", grid.size().x);
		let style = self.screen.style();
		style.set_property("min-width", &width).map_jserr()?;
		// an input method's own box opens where its text goes
		let cursor = grid.cursor().unwrap_or_default();
		let style = self.input.style();
		for (name, size, count) in
			[("left", "--column", cursor.x), ("top", "--row", cursor.y)]
		{
			style
				.set_property(name, &format!("calc(var({size}) * {count})"))
				.map_jserr()?;
		}
		OK
	}

	/// Where `ev` is on the screen, in cells.
	fn position(&self, ev: &web_sys::MouseEvent) -> Vec2 {
		let screen = self.screen.get_bounding_client_rect();
		let offset = Vec2::new(
			(f64::from(ev.client_x()) - screen.left()) as f32,
			(f64::from(ev.client_y()) - screen.top()) as f32,
		);
		match self.cell.cmpgt(Vec2::ZERO).all() {
			true => offset / self.cell,
			false => Vec2::ZERO,
		}
	}

	/// The keys the document says are held with `ev`'s and the subject was not
	/// told of, ie one pressed before the view had focus, and those it was told
	/// are and are not, each as its own edge.
	fn settle_modifiers(
		&mut self,
		ev: &web_sys::KeyboardEvent,
		surface: Entity,
	) -> Vec<KeyboardInput> {
		// AltGr is reported as ctrl and alt where it is typed with
		let is_alt_graph = ev.get_modifier_state("AltGraph");
		[
			(
				["ControlLeft", "ControlRight"],
				"Control",
				ev.ctrl_key() && !is_alt_graph,
			),
			(["ShiftLeft", "ShiftRight"], "Shift", ev.shift_key()),
			(
				["AltLeft", "AltRight"],
				"Alt",
				ev.alt_key() && !is_alt_graph,
			),
		]
		.into_iter()
		.filter(|(codes, ..)| !codes.contains(&ev.code().as_str()))
		.flat_map(|(codes, name, is_held)| {
			let codes = codes.map(key_code);
			let (told, others) = core::mem::take(&mut self.pressed)
				.into_iter()
				.partition::<Vec<_>, _>(|key| codes.contains(&key.key_code));
			self.pressed = others;
			match (is_held, told.is_empty()) {
				(true, true) => {
					let press = KeyboardInput {
						key_code: codes[0],
						logical_key: logical_key(name),
						state: ButtonState::Pressed,
						text: None,
						repeat: false,
						window: surface,
					};
					self.pressed.push(press.clone());
					vec![press]
				}
				(false, false) => told.into_iter().map(released).collect(),
				_ => {
					self.pressed.extend(told);
					default()
				}
			}
		})
		.collect()
	}

	/// The edges `ev` is, on `surface`.
	fn keys(
		&mut self,
		ev: &web_sys::KeyboardEvent,
		surface: Entity,
	) -> Vec<KeyboardInput> {
		let is_press = ev.type_() == "keydown";
		let mut keys = self.settle_modifiers(ev, surface);
		let name = ev.key();
		let code = key_code(&ev.code());
		let key = KeyboardInput {
			key_code: code,
			logical_key: logical_key(&name),
			state: match is_press {
				true => ButtonState::Pressed,
				false => ButtonState::Released,
			},
			// a key naming no character is named by a word
			text: (name.chars().count() == 1).then(|| name.as_str().into()),
			repeat: ev.repeat(),
			window: surface,
		};
		self.pressed.retain(|pressed| pressed.key_code != code);
		if is_press {
			self.pressed.push(key.clone());
		}
		keys.push(key);
		keys
	}

	/// What was typed with no key of its own, ie composed, as one key's text.
	fn typed(&self, surface: Entity) -> Vec<KeyboardInput> {
		if self.told.is_composing.get() {
			return default();
		}
		let text = self.input.value();
		self.input.set_value("");
		if text.is_empty() || !self.told.is_typed_in.get() {
			return default();
		}
		let press = KeyboardInput {
			key_code: KeyCode::Unidentified(NativeKeyCode::Unidentified),
			logical_key: Key::Unidentified(NativeKey::Unidentified),
			state: ButtonState::Pressed,
			text: Some(text.as_str().into()),
			repeat: false,
			window: surface,
		};
		vec![press.clone(), released(press)]
	}

	/// What the pointer did in `ev`, `None` for a button no program is told of.
	fn pointer(&self, ev: &web_sys::MouseEvent) -> Option<PointerInput> {
		let button = || match ev.button() {
			0 => Some(MouseButton::Left),
			1 => Some(MouseButton::Middle),
			2 => Some(MouseButton::Right),
			_ => None,
		};
		let kind = match ev.type_().as_str() {
			"pointerdown" => PointerInputKind::Pressed(button()?),
			"pointerup" => PointerInputKind::Released(button()?),
			// taken by the browser, ie to pan the page
			"pointercancel" => PointerInputKind::Released(MouseButton::Left),
			"pointermove" => PointerInputKind::Moved,
			"pointerleave" => PointerInputKind::Left,
			_ => {
				let wheel = ev.dyn_ref::<web_sys::WheelEvent>()?;
				let delta = Vec2::new(
					wheel.delta_x() as f32,
					// the document's counts down the page
					-wheel.delta_y() as f32,
				);
				let delta = match wheel.delta_mode() {
					web_sys::WheelEvent::DOM_DELTA_PIXEL => {
						delta / self.cell.max(Vec2::ONE)
					}
					web_sys::WheelEvent::DOM_DELTA_LINE => delta,
					_ => delta * self.rows.len() as f32,
				};
				PointerInputKind::Scrolled {
					unit: MouseScrollUnit::Pixel,
					delta,
				}
			}
		};
		let modifiers = [
			(ev.ctrl_key(), Modifiers::CTRL),
			(ev.shift_key(), Modifiers::SHIFT),
			(ev.alt_key(), Modifiers::ALT),
		]
		.into_iter()
		.filter_map(|(is_held, modifier)| is_held.then_some(modifier))
		.collect();
		PointerInput {
			position: self.position(ev),
			modifiers,
			kind,
		}
		.xsome()
	}
}

impl ViewTold {
	/// Listens on a view's `screen` and `input`, keeping from the page and the
	/// browser what is the subject's.
	fn listen(
		told: &Rc<Self>,
		screen: &web_sys::HtmlElement,
		input: &web_sys::HtmlTextAreaElement,
	) -> HtmlEventListener {
		let mut events = HtmlEventListener::queue();
		for name in ["keydown", "keyup"] {
			let told = told.clone();
			events = events.listen_filtered(
				name,
				input.clone(),
				move |ev: &web_sys::Event| told.takes_key(ev.unchecked_ref()),
			);
		}
		for (name, is_composing) in [
			("compositionstart", Some(true)),
			("compositionend", Some(false)),
			("input", None),
		] {
			let (told, node) = (told.clone(), input.clone());
			events = events.listen_filtered(
				name,
				input.clone(),
				move |ev: &web_sys::Event| {
					ev.stop_propagation();
					if let Some(is_composing) = is_composing {
						told.is_composing.set(is_composing);
						node.class_list()
							.toggle_with_force("composing", is_composing)
							.ok();
					}
					true
				},
			);
		}
		let is_pasted = told.clone();
		let is_wheeled = told.clone();
		let is_pressed = told.clone();
		let captured = screen.clone();
		events
			.listen_filtered(
				"paste",
				input.clone(),
				move |ev: &web_sys::Event| {
					is_pasted.takes_paste(ev.unchecked_ref())
				},
			)
			.listen("blur", input.clone())
			.listen_filtered("pointerdown", screen.clone(), move |ev| {
				// a drag is its view's wherever it goes
				captured
					.set_pointer_capture(
						ev.unchecked_ref::<web_sys::PointerEvent>()
							.pointer_id(),
					)
					.ok();
				true
			})
			.listen("pointermove", screen.clone())
			.listen("pointerup", screen.clone())
			.listen("pointercancel", screen.clone())
			.listen("pointerleave", screen.clone())
			.listen_filtered("wheel", screen.clone(), move |ev| {
				is_wheeled.takes_wheel(ev.unchecked_ref())
			})
			.listen_filtered("contextmenu", screen.clone(), move |ev| {
				// the button is the program's, the menu shift's
				let mouse = ev.unchecked_ref::<web_sys::MouseEvent>();
				if is_pressed.is_typed_in.get() && !mouse.shift_key() {
					ev.prevent_default();
				}
				false
			})
	}

	/// Whether the subject is given the key of `ev`, kept then from the page
	/// and from the browser. The page is given no key of a view typed in, and
	/// an input method or the browser's own chords theirs.
	fn takes_key(&self, ev: &web_sys::KeyboardEvent) -> bool {
		/// The code of a key an input method is given.
		const COMPOSED: u32 = 229;
		if !self.is_typed_in.get() {
			return false;
		}
		ev.stop_propagation();
		let name = ev.key();
		let is_composed = ev.is_composing()
			|| ev.key_code() == COMPOSED
			|| matches!(name.as_str(), "Dead" | "Process" | "Unidentified");
		let is_browsers = ev.meta_key()
			|| (ev.shift_key()
				&& (name == "Insert"
					|| ev.ctrl_key() && name.eq_ignore_ascii_case("v")));
		// a key let go is let go wherever it went down
		if is_composed || (is_browsers && ev.type_() == "keydown") {
			return false;
		}
		ev.prevent_default();
		true
	}

	/// Whether the subject is given what `ev` pastes.
	fn takes_paste(&self, ev: &web_sys::ClipboardEvent) -> bool {
		if !self.is_typed_in.get() {
			return false;
		}
		ev.stop_propagation();
		ev.prevent_default();
		let Some(text) = ev
			.clipboard_data()
			.and_then(|data| data.get_data("text/plain").ok())
			.filter(|text| !text.is_empty())
		else {
			return false;
		};
		self.pastes
			.borrow_mut()
			.push_back(text.replace("\r\n", "\n").replace('\r', "\n"));
		true
	}

	/// Whether the wheel of `ev` is the view's or its subject's, the page kept
	/// from scrolling by it.
	fn takes_wheel(&self, ev: &web_sys::WheelEvent) -> bool {
		let room = self.scroll_room.get();
		let is_taken = self.is_typed_in.get()
			|| (ev.delta_y() < 0. && room.above > 0)
			|| (ev.delta_y() > 0. && room.below > 0);
		// a pinch, which is the browser's to zoom by
		if !is_taken || ev.ctrl_key() {
			return false;
		}
		ev.prevent_default();
		true
	}
}

/// The release of `key`.
fn released(key: KeyboardInput) -> KeyboardInput {
	KeyboardInput {
		state: ButtonState::Released,
		repeat: false,
		..key
	}
}

/// The variant of `T` a document names `name`, bevy's names being the same
/// but for the meta key's.
fn named<T: FromReflect>(name: &str) -> Option<T> {
	let name = name.replace("Meta", "Super");
	T::from_reflect(&DynamicEnum::new(name, DynamicVariant::Unit))
}

/// The key a document calls by the code `code`.
fn key_code(code: &str) -> KeyCode {
	named(code).unwrap_or(KeyCode::Unidentified(NativeKeyCode::Unidentified))
}

/// What a document says a key means by `name`: its character, else its word.
fn logical_key(name: &str) -> Key {
	match name {
		" " => Key::Space,
		name if name.chars().count() == 1 => Key::Character(name.into()),
		name => named(name)
			.unwrap_or_else(|| Key::Unidentified(NativeKey::Web(name.into()))),
	}
}

/// System: hands on what each view's nodes heard since the last frame, in
/// order.
fn drain_views(
	mut views: Query<(Entity, &mut DomView)>,
	surfaces: SurfaceQuery,
	mut keys: MessageWriter<KeyboardInput>,
	mut pointer: PlacedPointer,
) {
	for (view, mut painted) in views.iter_mut() {
		let nodes = &mut *painted.bypass_change_detection().0;
		while let Some(ev) = nodes.events.try_next_event() {
			let Some(surface) = surfaces.surface_of(view) else {
				continue;
			};
			match ev.type_().as_str() {
				"keydown" | "keyup" => {
					keys.write_batch(nodes.keys(ev.unchecked_ref(), surface));
				}
				"compositionstart" => {}
				"compositionend" | "input" => {
					keys.write_batch(nodes.typed(surface));
				}
				"paste" => {
					let text = nodes.told.pastes.borrow_mut().pop_front();
					if let Some(text) = text {
						keys.write_batch(paste_inputs(&text, surface));
					}
				}
				"blur" => {
					keys.write_batch(nodes.pressed.drain(..).map(released));
				}
				_ => {
					if let Some(input) = nodes.pointer(ev.unchecked_ref()) {
						pointer.input(surface, view, input);
					}
				}
			}
		}
		// one no longer typed in, ie whose subject a key has ended, hears no
		// key let go
		if !nodes.told.is_typed_in.get() {
			keys.write_batch(nodes.pressed.drain(..).map(released));
		}
	}
}

/// System: paints each view its subject's cells, or its own, into the element
/// it paints as, and its children where it has none.
fn paint_views(
	mut views: Query<
		(
			Entity,
			&DomNode,
			Option<&SubjectRef>,
			Option<Ref<CellGrid>>,
			Option<&mut DomView>,
		),
		With<View>,
	>,
	grids: Query<Ref<CellGrid>>,
	mut commands: Commands,
) -> Result {
	for (view, node, subject, own, painted) in views.iter_mut() {
		let Some(host) = node.element() else {
			continue;
		};
		let Some(mut painted) =
			painted.filter(|painted| painted.0.host == *host)
		else {
			// painted in the next frame, once it is told its size
			let nodes = ViewNodes::new(host)?;
			commands
				.entity(view)
				.insert(DomView(SendWrapper::new(nodes)));
			continue;
		};
		let nodes = &mut *painted.bypass_change_detection().0;
		nodes.measure()?;
		let grid = subject.and_then(|subject| {
			own.map(|grid| (view, grid)).or_else(|| {
				let subject = subject.subject();
				grids.get(subject).ok().map(|grid| (subject, grid))
			})
		});
		// a subject with nothing to show yet is here all the same
		nodes.slot.set_hidden(subject.is_some());
		let next = grid
			.as_ref()
			.map(|(entity, grid)| (*entity, grid.last_changed()));
		if next == nodes.painted {
			continue;
		}
		nodes.painted = next;
		match grid {
			Some((_, grid)) => {
				nodes.show(&grid)?;
				nodes.screen.set_hidden(false);
			}
			None => nodes.screen.set_hidden(true),
		}
	}
	OK
}

/// System: writes on each view's element the states a rule may select it by.
fn write_view_states(
	views: Query<
		(&DomNode, &ElementStateMap),
		(With<View>, Or<(Changed<ElementStateMap>, Changed<DomNode>)>),
	>,
) -> Result {
	for (node, states) in views.iter() {
		let Some(element) = node.element() else {
			continue;
		};
		for state in View::STATES {
			let ElementState::Custom(name) = &state else {
				continue;
			};
			let attribute = format!("data-state-{name}");
			match states.contains(&state) {
				true => element.set_attribute(&attribute, "").map_jserr()?,
				false => element.remove_attribute(&attribute).map_jserr()?,
			}
		}
	}
	OK
}

/// System: tells each view's listeners what they decide by.
fn tell_views(
	views: Query<(
		&DomView,
		Has<LeaseHolderOf>,
		Has<Focus>,
		Option<&ViewScrollRoom>,
	)>,
) {
	for (painted, holds_lease, has_focus, room) in views.iter() {
		let told = &painted.0.told;
		told.is_typed_in.set(holds_lease && has_focus);
		told.scroll_room.set(room.copied().unwrap_or_default());
	}
}

/// System: offers each subject of cells how many the box of the view holding
/// its lease has room for, none while the view is hidden.
fn offer_dom_sizes(
	holders: Query<(&DomView, &LeaseHolderOf)>,
	subjects: Query<
		(Option<&OfferedSize>, Option<&OfferedScale>),
		With<CellGrid>,
	>,
	mut commands: Commands,
) {
	/// What of a cell a box may lack and still fit it, by rounding alone.
	const ROUNDED: f32 = 0.02;
	for (painted, lease) in holders.iter() {
		let nodes = &painted.0;
		let subject = lease.subject();
		let Ok((held, held_scale)) = subjects.get(subject) else {
			continue;
		};
		if !nodes.cell.cmpgt(Vec2::ZERO).all() {
			continue;
		}
		let size = (nodes.told.content.get() / nodes.cell + ROUNDED)
			.floor()
			.as_uvec2();
		if size.cmpeq(UVec2::ZERO).any() {
			continue;
		}
		let (size, scale) =
			(OfferedSize(size), OfferedScale(nodes.cell.y.recip()));
		if held != Some(&size) || held_scale != Some(&scale) {
			commands.entity(subject).try_insert((size, scale));
		}
	}
}

/// System: a view the world took focus from, ie by [`LeaveView`], gives up the
/// document's, the next step of it going on from there. Judged by where the frame
/// leaves the focus: the document tells of each step it took since the last, and
/// one that ends at the view has passed others on the way.
fn blur_left_views(
	mut left: RemovedComponents<Focus>,
	views: Query<&DomView, Without<Focus>>,
) -> Result {
	for painted in left.read().filter_map(|view| views.get(view).ok()) {
		painted.0.input.blur().map_jserr()?;
	}
	OK
}

#[cfg(all(test, feature = "testing"))]
mod test {
	use super::super::test_ext::*;
	use super::*;

	/// A page of one view of an echo, painted, whose user owns it.
	struct Page {
		app: App,
		surface: Entity,
		echo: Entity,
		view: Entity,
		target: web_sys::Element,
	}

	impl Page {
		/// The page, its element `style`d and its cells measured.
		async fn new(style: &str) -> Self {
			let mut app = dom_app();
			app.install_types::<TestSubjectPlugin>();
			let key = Rkey::parse("echo").unwrap();
			let echo = app
				.world_mut()
				.spawn((
					Subject::new(key.clone()),
					SubjectOwner(Caller::Package),
					EchoSubject::default(),
				))
				.id();
			let host = app.world_mut().spawn_empty().id();
			app.world_mut()
				.entity_mut(host)
				.insert((SurfaceRef(host), SurfaceCaller(Caller::Package)));
			let view = app
				.world_mut()
				.spawn((EchoView, View::new(key), ChildOf(host), children![
					Value::str("This has ended.")
				]))
				.id();
			let target = paint(&mut app, host);
			let mut page = Self {
				app,
				surface: host,
				echo,
				view,
				target,
			};
			page.host().set_attribute("style", style).unwrap();
			page.settle().await;
			page
		}

		/// Runs frames until the document has told what it measured.
		async fn settle(&mut self) {
			for _ in 0..4 {
				self.app.update();
				time_ext::sleep(Duration::from_millis(40)).await;
			}
			self.app.update();
		}

		fn world(&mut self) -> &mut World { self.app.world_mut() }

		/// The view's element.
		fn host(&self) -> web_sys::Element {
			self.target.first_element_child().unwrap()
		}

		/// The first element within the view's paint matching `selector`.
		fn painted(&self, selector: &str) -> web_sys::HtmlElement {
			self.host()
				.shadow_root()
				.unwrap()
				.query_selector(selector)
				.unwrap()
				.unwrap()
				.unchecked_into()
		}

		/// What its rows show.
		fn text(&self) -> String {
			let screen = self.painted(".screen");
			(0..screen.children().length())
				.filter_map(|i| screen.children().item(i))
				.map(|row| row.text_content().unwrap_or_default())
				.collect::<Vec<_>>()
				.join("\n")
		}

		/// Focuses the view as its owner, the lease its own.
		fn take(&mut self) {
			let view = self.view;
			let world = self.world();
			world
				.with_state::<LeaseQuery, _>(|mut leases| {
					leases.take(view, &Caller::Package)
				})
				.unwrap();
			world.flush();
			self.painted(".input").focus().unwrap();
			self.app.update();
		}

		/// Whether the browser would still act on a key pressed in the view.
		fn press(
			&mut self,
			name: &str,
			key: &str,
			code: &str,
			ctrl: bool,
		) -> bool {
			let init = web_sys::KeyboardEventInit::new();
			init.set_key(key);
			init.set_code(code);
			init.set_ctrl_key(ctrl);
			init.set_bubbles(true);
			init.set_composed(true);
			init.set_cancelable(true);
			let ev = web_sys::KeyboardEvent::new_with_keyboard_event_init_dict(
				name, &init,
			)
			.unwrap();
			let is_browsers =
				self.painted(".input").dispatch_event(&ev).unwrap();
			self.app.update();
			self.app.update();
			is_browsers
		}

		fn typed(&mut self) -> String {
			let echo = self.echo;
			self.world().get::<EchoSubject>(echo).unwrap().typed.clone()
		}
	}

	/// A view shows its subject's cells, the cursor's in opposite colors and
	/// a glyph of its own face in its own columns, and the page's children in
	/// their place once it is gone.
	#[beet_core::test(browser)]
	async fn paints_what_its_subject_shows() {
		let mut page = Page::new("").await;
		page.host().has_attribute("data-state-view").xpect_true();
		page.painted("slot").hidden().xpect_true();
		let echo = page.echo;
		page.world().get_mut::<EchoSubject>(echo).unwrap().typed =
			"a <b>\n é".into();
		page.app.update();
		page.app.update();
		page.text().xpect_eq("a <b>\n é \n");
		page.painted(".row:nth-child(2) .wide")
			.text_content()
			.xpect_eq(Some("é".into()));
		page.painted(".row:nth-child(2) span:last-child")
			.style()
			.css_text()
			.xpect_contains("canvastext");
		page.world().entity_mut(echo).despawn();
		page.app.update();
		page.app.update();
		page.painted(".screen").hidden().xpect_true();
		page.painted("slot").hidden().xpect_false();
		page.host()
			.has_attribute("data-state-no-subject")
			.xpect_true();
	}

	/// A view focused before it is painted is typed in once it is, and is one a
	/// step of focus reaches.
	#[beet_core::test(browser)]
	async fn is_focused_ahead_of_its_paint() {
		let mut page = Page::new("").await;
		let surface = page.surface;
		let key = Rkey::parse("echo").unwrap();
		let view = page
			.world()
			.spawn((EchoView, View::new(key), ChildOf(surface)))
			.id();
		page.world().trigger(RequestFocus { entity: view });
		// no waiting, which would have another test take the document's focus
		page.app.update();
		let host = html_element(page.world(), view);
		host.tab_index().xpect_eq(0);
		document_ext::document()
			.active_element()
			.unwrap()
			.is_same_node(Some(&host))
			.xpect_true();
		host.shadow_root()
			.unwrap()
			.active_element()
			.unwrap()
			.matches(".input")
			.unwrap()
			.xpect_true();
	}

	/// A view the focus comes back to within one frame, having been elsewhere,
	/// keeps it.
	#[beet_core::test(browser)]
	async fn keeps_the_focus_that_passed_another() {
		let mut page = Page::new("").await;
		let surface = page.surface;
		let button = page
			.world()
			.spawn((Element::new("button"), ChildOf(surface)))
			.id();
		page.app.update();
		page.take();
		html_element(page.world(), button).focus().unwrap();
		page.painted(".input").focus().unwrap();
		page.app.update();
		page.press("keydown", "a", "KeyA", false).xpect_false();
		page.typed().xpect_eq("a");
	}

	/// Keys are the subject's while its view has the lease and the focus, the
	/// browser acting on none, and the page's again as it is left, no modifier
	/// held on.
	#[beet_core::test(browser)]
	async fn types_only_with_the_lease_and_the_focus() {
		let mut page = Page::new("").await;
		page.press("keydown", "a", "KeyA", false).xpect_true();
		page.typed().xpect_eq("");
		page.take();
		page.press("keydown", "a", "KeyA", false).xpect_false();
		page.press("keyup", "a", "KeyA", false).xpect_false();
		page.press("keydown", "Tab", "Tab", false).xpect_false();
		page.press("keyup", "Tab", "Tab", false);
		page.typed().xpect_eq("a");
		page.press("keydown", "Control", "ControlLeft", true);
		page.press("keydown", "]", "BracketRight", true)
			.xpect_false();
		page.settle().await;
		let view = page.view;
		page.world().entity(view).contains::<Focus>().xpect_false();
		page.press("keydown", "b", "KeyB", false).xpect_true();
		page.take();
		page.press("keydown", "c", "KeyC", false).xpect_false();
		page.typed().xpect_eq("ac");
		let surface = page.surface;
		page.world()
			.resource::<SurfaceModifiers>()
			.held(surface)
			.xpect_eq(Modifiers::empty());
	}

	/// The keys that end a subject are held no more once it is gone, though the
	/// view hears none of them let go.
	#[beet_core::test(browser)]
	async fn holds_no_key_of_a_subject_that_ended() {
		let mut page = Page::new("").await;
		page.take();
		page.press("keydown", "Control", "ControlLeft", true);
		let surface = page.surface;
		page.world()
			.resource::<SurfaceModifiers>()
			.held(surface)
			.xpect_eq(Modifiers::CTRL);
		let echo = page.echo;
		page.world().entity_mut(echo).despawn();
		page.app.update();
		page.press("keyup", "Control", "ControlLeft", false);
		page.world()
			.resource::<SurfaceModifiers>()
			.held(surface)
			.xpect_eq(Modifiers::empty());
	}

	/// What is composed, or typed by a keyboard naming no key, is typed once
	/// it is whole, and a paste is one.
	#[beet_core::test(browser)]
	async fn types_what_is_composed_and_pasted() {
		let mut page = Page::new("").await;
		page.take();
		let input = page
			.painted(".input")
			.unchecked_into::<web_sys::HtmlTextAreaElement>();
		fire(&input, &bubbling("compositionstart"));
		input.set_value("に");
		fire(&input, &bubbling("input"));
		page.app.update();
		page.typed().xpect_eq("");
		input.set_value("日本");
		fire(&input, &bubbling("compositionend"));
		page.app.update();
		input.value().xpect_eq("");
		page.typed().xpect_eq("日本");
		let data = web_sys::DataTransfer::new().unwrap();
		data.set_data("text/plain", "x\r\ny").unwrap();
		let init = web_sys::ClipboardEventInit::new();
		init.set_clipboard_data(Some(&data));
		init.set_bubbles(true);
		init.set_cancelable(true);
		let paste =
			web_sys::ClipboardEvent::new_with_event_init_dict("paste", &init)
				.unwrap();
		fire(&input, &paste).xpect_false();
		page.app.update();
		page.typed().xpect_eq("日本x\ny");
	}

	/// The subject is offered what of the view's box its cells fit into, as
	/// the box changes, and nothing while another holds the lease.
	#[beet_core::test(browser)]
	async fn offers_the_cells_its_box_holds() {
		const STYLE: &str =
			"font: 20px monospace; padding: 5px; height: 100px;";
		let mut page = Page::new(&format!("{STYLE} width: 240px")).await;
		let echo = page.echo;
		page.world().get::<OfferedSize>(echo).xpect_none();
		page.take();
		let row = page.painted(".row").get_bounding_client_rect().height();
		let first = page.world().get::<OfferedSize>(echo).unwrap().0;
		(first.x > 10 && first.x < 30).xpect_true();
		first.y.xpect_eq((100. / row) as u32);
		page.host()
			.set_attribute("style", &format!("{STYLE} width: 480px"))
			.unwrap();
		page.settle().await;
		let next = page.world().get::<OfferedSize>(echo).unwrap().0;
		(next.x > first.x + 10).xpect_true();
		// drawn at what it was offered, a cell as wide as it was measured
		let screen = page.painted(".screen").get_bounding_client_rect();
		(screen.width() <= 480. && screen.width() > 440.).xpect_true();
	}
}
