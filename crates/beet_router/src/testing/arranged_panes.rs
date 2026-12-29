//! [`ArrangedPanes`], where the panes of a workspace sit on any surface.
use super::*;
use beet_core::prelude::*;
use bevy::input::keyboard::Key;

/// A pane as a surface lays it out.
pub struct ShownPane {
	/// Its shown tab.
	pub title: String,
	/// Where it starts and its size, each of the box all share.
	pub left: f32,
	pub top: f32,
	pub width: f32,
	pub height: f32,
	/// How far down its page is scrolled, in the units of its surface.
	pub scrolled: f32,
	/// Whether it is the one its user is in.
	pub is_current: bool,
}

/// What a suite over a workspace does with a surface beyond [`SurfaceHost`]:
/// opens panes from its menu, and reads where they sit.
#[allow(async_fn_in_trait)]
pub trait ArrangedPanes: SurfaceHost {
	/// Activates the `nth` control of the page's menu, by the keyboard alone.
	async fn open_from_menu(&mut self, nth: usize) {
		self.focus_menu().await;
		for _ in 0..nth {
			self.press(Key::Tab).await;
		}
		self.press(Key::Enter).await;
	}

	/// Moves the focus to the first control of the page's menu, by its key.
	async fn focus_menu(&mut self) {
		self.chord(&[Key::Alt], Key::Character("o".into())).await;
	}

	/// Every pane shown.
	async fn panes(&mut self) -> Vec<ShownPane>;

	/// Whether what is typed goes to a subject, its view having the focus.
	async fn is_in_view(&mut self) -> bool;

	/// Wait until what is typed goes to a subject ([`is_in_view`]), which a pane
	/// already its user's says nothing of while a link's page is still to
	/// arrive.
	///
	/// [`is_in_view`]: Self::is_in_view
	async fn wait_for_view(&mut self) {
		poll_ext::poll_async_with(
			async || {
				Ok(match self.is_in_view().await {
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				})
			},
			Duration::from_secs(30),
			Duration::from_millis(50),
		)
		.await
		.unwrap_or_else(|err| panic!("no view took the focus: {err}"))
	}

	/// Wait until the pane titled `title` is scrolled as `is_met` says, by how
	/// far down it is.
	async fn wait_for_scroll(
		&mut self,
		title: &str,
		is_met: impl Fn(f32) -> bool,
	) -> f32 {
		let mut last = None;
		poll_ext::poll_async_with(
			async || {
				last = self
					.panes()
					.await
					.into_iter()
					.find(|pane| pane.title == title)
					.map(|pane| pane.scrolled);
				Ok(match last {
					Some(scrolled) if is_met(scrolled) => {
						ControlFlow::Break(scrolled)
					}
					_ => ControlFlow::Continue(()),
				})
			},
			Duration::from_secs(30),
			Duration::from_millis(50),
		)
		.await
		.unwrap_or_else(|err| {
			panic!("the pane {title:?} never scrolled so, last {last:?}: {err}")
		})
	}

	/// The panes shown, left to right, those of one column joined by `/` and
	/// the one its user is in marked `*`.
	async fn arrangement(&mut self) -> String {
		let mut panes = self.panes().await;
		panes.sort_by(|a, b| {
			(a.left, a.top).partial_cmp(&(b.left, b.top)).unwrap()
		});
		panes
			.chunk_by(|above, below| (above.left - below.left).abs() < 0.01)
			.map(|column| {
				column
					.iter()
					.map(|pane| match pane.is_current {
						true => format!("{}*", pane.title),
						false => pane.title.clone(),
					})
					.collect::<Vec<_>>()
					.join("/")
			})
			.collect::<Vec<_>>()
			.join(" ")
	}

	/// Wait until the panes sit as `expected`.
	async fn wait_for_arrangement(&mut self, expected: &str) {
		let mut last = String::new();
		poll_ext::poll_async_with(
			async || {
				last = self.arrangement().await;
				Ok(match last == expected {
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				})
			},
			Duration::from_secs(30),
			Duration::from_millis(50),
		)
		.await
		.unwrap_or_else(|err| {
			panic!("the panes never sat {expected:?}, last {last:?}: {err}")
		})
	}

	/// The width and height of the pane titled `title`, in hundredths of what
	/// all share.
	async fn share_of(&mut self, title: &str) -> UVec2 {
		self.panes()
			.await
			.into_iter()
			.find(|pane| pane.title == title)
			.map(|pane| {
				(Vec2::new(pane.width, pane.height) * 100.)
					.round()
					.as_uvec2()
			})
			.unwrap_or_default()
	}

	/// Wait until `is_met` by the share of the pane titled `title`.
	async fn wait_for_share(
		&mut self,
		title: &str,
		is_met: impl Fn(UVec2) -> bool,
	) {
		poll_ext::poll_async_with(
			async || {
				Ok(match is_met(self.share_of(title).await) {
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				})
			},
			Duration::from_secs(30),
			Duration::from_millis(50),
		)
		.await
		.unwrap_or_else(|err| {
			panic!("the pane {title:?} never took its size: {err}")
		})
	}
}

#[cfg(any(feature = "tui", all(feature = "pixel", feature = "surface_input")))]
impl<S: PaintedSurface> ArrangedPanes for EntryHost<S> {
	async fn panes(&mut self) -> Vec<ShownPane> {
		AsyncRunner::step(&mut self.app).await;
		let surface = self.host;
		shown_panes(self.app.world_mut(), surface)
	}

	async fn is_in_view(&mut self) -> bool {
		use beet_ui::prelude::*;
		AsyncRunner::step(&mut self.app).await;
		let surface = self.host;
		self.app.world_mut().with_state::<(
			Query<Entity, (With<Focus>, With<View>)>,
			SurfaceQuery,
		), _>(|(focused, surfaces)| {
			focused.iter().any(|view| surfaces.matches(view, surface))
		})
	}
}

/// The panes painted on `surface`, read off their boxes and what heads them as
/// a browser's are, so what is asserted is what was laid out rather than the
/// records it was laid out from.
#[cfg(any(feature = "tui", all(feature = "pixel", feature = "surface_input")))]
fn shown_panes(world: &mut World, surface: Entity) -> Vec<ShownPane> {
	use beet_ui::prelude::*;
	use beet_ui::style::Display;
	use beet_ui::style::LayoutStyle;
	world.with_state::<(
		Query<(Entity, &Classes, &LayoutRect, &LayoutStyle)>,
		Query<&Value>,
		Query<&ScrollPosition>,
		SurfaceQuery,
		RenderTreeQuery,
	), _>(|(elements, values, scrolls, surfaces, tree)| {
		let is = |classes: &Classes, name: &str| {
			classes.iter().any(|class| class.as_selector() == name)
		};
		elements
			.iter()
			.filter(|(entity, classes, _, style)| {
				is(classes, "pane")
					&& style.display != Display::None
					&& surfaces.matches(*entity, surface)
			})
			.filter_map(|(pane, classes, rect, _)| {
				// past the wrapper of the record it is listed from
				let whole = tree
					.iter_ancestors_inclusive(pane)
					.filter_map(|entity| elements.get(entity).ok())
					.find(|(_, classes, ..)| is(classes, "panes"))?
					.2
					.0;
				let size = whole.size().as_vec2();
				let title = tree
					.iter_descendants_inclusive(pane)
					.find(|entity| {
						elements.get(*entity).is_ok_and(|(_, classes, ..)| {
							is(classes, "shown-pane-tab")
						})
					})
					.map(|tab| {
						tree.iter_descendants_inclusive(tab)
							.filter_map(|entity| values.get(entity).ok())
							.map(Value::to_string)
							.collect::<String>()
					})
					.unwrap_or_default();
				let scrolled = tree
					.iter_descendants_inclusive(pane)
					.filter(|entity| {
						elements.get(*entity).is_ok_and(|(_, classes, ..)| {
							is(classes, "pane-body")
						})
					})
					.find_map(|body| scrolls.get(body).ok())
					.map(|scroll| scroll.offset.y as f32)
					.unwrap_or_default();
				let start = (rect.0.min - whole.min).as_vec2() / size;
				let extent = rect.0.size().as_vec2() / size;
				ShownPane {
					title,
					left: start.x,
					top: start.y,
					width: extent.x,
					height: extent.y,
					scrolled,
					is_current: is(classes, "current-pane"),
				}
				.xsome()
			})
			.collect()
	})
}

#[cfg(all(feature = "webdriver", not(target_arch = "wasm32")))]
impl ArrangedPanes for BrowserHost {
	async fn panes(&mut self) -> Vec<ShownPane> {
		let shown = self
			.evaluate(
				"JSON.stringify([...document.querySelectorAll('.pane')]
					.filter(pane => pane.getClientRects().length)
					.map(pane => {
						const box = pane.getBoundingClientRect();
						const whole = pane.parentElement.getBoundingClientRect();
						return {
							title: pane.querySelector('.shown-pane-tab')?.textContent ?? '',
							left: (box.left - whole.left) / whole.width,
							top: (box.top - whole.top) / whole.height,
							width: box.width / whole.width,
							height: box.height / whole.height,
							scrolled: pane.querySelector('.pane-body')?.scrollTop ?? 0,
							current: pane.classList.contains('current-pane'),
						};
					}))",
			)
			.await
			.unwrap();
		Value::parse_json(shown.as_str().unwrap())
			.unwrap()
			.as_list()
			.unwrap()
			.iter()
			.map(|pane| {
				let number = |field: &str| {
					pane.get(field).unwrap().as_f64().unwrap() as f32
				};
				ShownPane {
					title: pane.get("title").unwrap().as_str().unwrap().into(),
					left: number("left"),
					top: number("top"),
					width: number("width"),
					height: number("height"),
					scrolled: number("scrolled"),
					is_current: pane.get("current").unwrap().as_bool().unwrap(),
				}
			})
			.collect()
	}

	async fn is_in_view(&mut self) -> bool {
		// a view is the one element focused through its shadow tree
		self.evaluate("!!document.activeElement?.shadowRoot")
			.await
			.unwrap()
			.as_bool()
			.unwrap()
	}
}
