//! [`ArrangedPanes`], where the panes of a workspace sit on any surface.
use super::*;
use beet_core::prelude::*;
use beet_ui::prelude::*;
use bevy::input::keyboard::Key;

/// A pane as a surface lays it out.
pub struct ShownPane {
	/// Its shown tab.
	pub title: String,
	/// Where it starts and how wide it is, each of the box all share.
	pub left: f32,
	pub top: f32,
	pub width: f32,
	/// Whether it is the one its user is in.
	pub is_current: bool,
}

/// What a suite over a workspace does with a surface beyond [`SurfaceHost`]:
/// opens panes from its menu, and reads where they sit.
#[allow(async_fn_in_trait)]
pub trait ArrangedPanes: SurfaceHost {
	/// Activates the `nth` control of the page's menu, by the keyboard alone.
	async fn open_from_menu(&mut self, nth: usize) {
		self.chord(&[Key::Alt], Key::Character("o".into())).await;
		for _ in 0..nth {
			self.press(Key::Tab).await;
		}
		self.press(Key::Enter).await;
	}


	/// Every pane shown.
	async fn panes(&mut self) -> Vec<ShownPane>;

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

	/// The width of the pane titled `title`, in hundredths of what all share.
	async fn share_of(&mut self, title: &str) -> u32 {
		self.panes()
			.await
			.into_iter()
			.find(|pane| pane.title == title)
			.map(|pane| (pane.width * 100.).round() as u32)
			.unwrap_or_default()
	}

	/// Wait until `is_met` by the share of the pane titled `title`.
	async fn wait_for_share(
		&mut self,
		title: &str,
		is_met: impl Fn(u32) -> bool,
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
			panic!("the pane {title:?} never took its width: {err}")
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
}

/// The panes of `surface` as they are arranged.
#[cfg(any(feature = "tui", all(feature = "pixel", feature = "surface_input")))]
fn shown_panes(world: &mut World, surface: Entity) -> Vec<ShownPane> {
	world.with_state::<(
		Query<Entity, With<Panes>>,
		Query<(), With<CurrentPane>>,
		PaneQuery,
		SurfaceQuery,
	), _>(|(containers, current, panes, surfaces)| {
		let Some(container) = containers
			.iter()
			.find(|container| surfaces.matches(*container, surface))
		else {
			return Vec::new();
		};
		let columns = panes.columns(container);
		let whole = columns.iter().map(|column| column.width).sum::<f32>();
		let mut left = 0.;
		let mut shown = Vec::new();
		for column in columns {
			let width = column.width / whole;
			for (row, (pane, _)) in column.panes.iter().enumerate() {
				if !column.tabbed || row == column.shown {
					shown.push(ShownPane {
						title: panes.place(*pane).unwrap().title.to_string(),
						left,
						top: row as f32,
						width,
						is_current: current.contains(*pane),
					});
				}
			}
			left += width;
		}
		shown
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
					is_current: pane.get("current").unwrap().as_bool().unwrap(),
				}
			})
			.collect()
	}
}
