//! [`ShapePlacement`], where the style system places a shape against its
//! view.
use crate::prelude::*;
use beet_ui::style::AlignSelf;
use beet_ui::style::Length;
use beet_ui::style::properties::*;
use bevy::shape::Aabb2d;

/// Where a shape sits in its view, read from the cascade as an absolutely
/// positioned box's place is: the insets `top`, `right`, `bottom` and `left`,
/// a `Px` one view unit and a `Percent` of the view, and `justify-self` and
/// `align-self` aligning it across and down.
///
/// Every shape is out of flow, placed against the nearest [`ShapeView`]'s
/// view. A placement answers a translation of the shape's untransformed
/// bounds, so a tweened scale or spin never moves it, and its [`Transform`]
/// applies on top. A shape with no placement sits at its origin, where its
/// [`Transform`] alone places it, as in plain bevy.
///
/// ```html
/// <Rule class="centered" align-self="Center" justify-self="Center"/>
/// <Rule class="top" top="Px(0)"/>
/// ```
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ShapePlacement {
	/// Where the shape sits across, `justify-self`.
	pub justify: AlignSelf,
	/// Where the shape sits down, `align-self`.
	pub align: AlignSelf,
	/// How far each edge is from the view's, `[top, right, bottom, left]`,
	/// `None` for `auto`.
	pub inset: [Option<Length>; 4],
}

impl ShapePlacement {
	/// `entity`'s placement as its cascade resolves it.
	pub fn resolve(
		rules: &RuleSetQuery,
		entity: Entity,
		memo: &mut CascadeMemo,
	) -> Self {
		Self {
			justify: rules
				.resolve(entity, JustifySelfProp, memo)
				.unwrap_or_default(),
			align: rules
				.resolve(entity, AlignSelfProp, memo)
				.unwrap_or_default(),
			inset: [
				rules.resolve(entity, InsetTop, memo),
				rules.resolve(entity, InsetRight, memo),
				rules.resolve(entity, InsetBottom, memo),
				rules.resolve(entity, InsetLeft, memo),
			],
		}
	}

	/// The translation placing `bounds` against `view`, zero along an axis
	/// declaring neither an inset nor an alignment.
	///
	/// ```
	/// # use beet_vector::prelude::*;
	/// # use beet_ui::style::*;
	/// # use beet_ui::style::properties::*;
	/// # use beet_core::prelude::*;
	/// # use bevy::shape::Aabb2d;
	/// let view = Rect::new(-5., -5., 5., 5.);
	/// let bounds = Aabb2d::new(Vec2::new(1., 1.), Vec2::splat(1.));
	/// ShapePlacement {
	/// 	justify: AlignSelf::Center,
	/// 	inset: [Some(Length::Px(0.)), None, None, None],
	/// 	..default()
	/// }
	/// .translation(view, bounds)
	/// .xpect_eq(Vec2::new(-1., -5.));
	/// ```
	pub fn translation(&self, view: Rect, bounds: Aabb2d) -> Vec2 {
		let [top, right, bottom, left] = self.inset;
		Vec2::new(
			Self::along(
				self.justify,
				[left, right],
				[view.min.x, view.max.x],
				[bounds.min.x, bounds.max.x],
			),
			Self::along(self.align, [top, bottom], [view.min.y, view.max.y], [
				bounds.min.y,
				bounds.max.y,
			]),
		)
	}

	/// The translation along one axis: the view shrunk by the insets, and the
	/// bounds aligned in it, to its start where only the start inset is
	/// declared and its end where only the end one is.
	fn along(
		align: AlignSelf,
		[start, end]: [Option<Length>; 2],
		[view_min, view_max]: [f32; 2],
		[min, max]: [f32; 2],
	) -> f32 {
		let size = view_max - view_min;
		let units = |length: Option<Length>| {
			length
				.map(|length| Self::view_units(length, size))
				.unwrap_or(0.)
		};
		let (area_min, area_max) =
			(view_min + units(start), view_max - units(end));
		let align = match (align, start, end) {
			(AlignSelf::Start | AlignSelf::Center | AlignSelf::End, ..) => {
				align
			}
			(_, Some(_), _) => AlignSelf::Start,
			(_, None, Some(_)) => AlignSelf::End,
			(_, None, None) => return 0.,
		};
		match align {
			AlignSelf::Start => area_min - min,
			AlignSelf::End => area_max - max,
			_ => (area_min + area_max - min - max) / 2.,
		}
	}

	/// `length` in view units along an axis `size` long: a `Px` one unit, a
	/// `Percent` of `size`, a `Rem` sixteen.
	fn view_units(length: Length, size: f32) -> f32 {
		match length {
			Length::Percent(percent) => percent / 100. * size,
			length => length.into_px(Vec2::splat(size)),
		}
	}
}

#[cfg(test)]
mod test {
	use super::super::test_ext::*;
	use crate::prelude::*;
	use beet_ui::style;
	use beet_ui::style::properties::*;
	use beet_ui::style::*;
	// a shape's own transform, not the css value of the same name
	use bevy::prelude::Transform;

	/// An inline style declaring `top` and `left`, where given.
	fn insets(top: Option<Length>, left: Option<Length>) -> InlineStyle {
		let mut style = InlineStyle::default();
		if let Some(top) = top {
			style.insert_value(InsetTop, top).unwrap();
		}
		if let Some(left) = left {
			style.insert_value(InsetLeft, left).unwrap();
		}
		style
	}

	/// A view showing `[0, 10]` both ways, holding a circle of radius one
	/// spread with `bundle`, answering both.
	fn placed_circle(
		world: &mut World,
		bundle: impl Bundle,
	) -> (Entity, Entity) {
		let view = world
			.spawn(ShapeView {
				size: Vec2::splat(10.),
				min: Some(Vec2::ZERO),
			})
			.id();
		let circle = world
			.spawn((CircleShape { radius: 1. }, bundle, ChildOf(view)))
			.id();
		(view, circle)
	}

	/// `circle`'s `transform` as the web serves it and the terminal
	/// rasterizes it, which agree.
	fn placed(world: &mut World, view: Entity, circle: Entity) -> String {
		let transform = attribute(world, circle, "transform").unwrap();
		web(world, view)
			.0
			.xpect_contains(format!("transform=\"{transform}\""));
		raster(world, view)
			.xpect_contains(format!("transform=\"{transform}\""));
		transform
	}

	/// A shape centered by a class, at the top by its own declaration, and
	/// in by a percent of the view, alike on both targets.
	#[beet_core::test]
	fn places_on_both_targets() {
		let mut world = world();
		world
			.global_mut()
			.get_mut::<RuleSet>()
			.unwrap()
			.insert_rule(
				Rule::class("centered")
					.with_value(
						style::properties::AlignSelfProp,
						AlignSelf::Center,
					)
					.with_value(
						style::properties::JustifySelfProp,
						AlignSelf::Center,
					),
			);
		let (view, circle) =
			placed_circle(&mut world, Classes::new(["centered"]));
		placed(&mut world, view, circle).xpect_eq("translate(5 5)");
		let (view, circle) =
			placed_circle(&mut world, insets(Some(Length::Px(0.)), None));
		placed(&mut world, view, circle).xpect_eq("translate(0 1)");
		let (view, circle) = placed_circle(
			&mut world,
			insets(None, Some(Length::Percent(50.))).xtap(|style| {
				style.insert_value(InsetBottom, Length::Px(1.)).unwrap();
			}),
		);
		placed(&mut world, view, circle).xpect_eq("translate(6 8)");
	}

	/// A placement moves the untransformed bounds, the [`Transform`] then
	/// applying on top, so a spin never moves the shape.
	#[beet_core::test]
	fn transforms_after_placing() {
		let mut world = world();
		let mut centered = InlineStyle::default();
		centered
			.insert_value(AlignSelfProp, AlignSelf::Center)
			.unwrap();
		centered
			.insert_value(JustifySelfProp, AlignSelf::Center)
			.unwrap();
		let (view, circle) = placed_circle(
			&mut world,
			(
				centered,
				Transform::from_xyz(1., 0., 0.)
					.with_rotation(Quat::from_rotation_z(90f32.to_radians())),
			),
		);
		placed(&mut world, view, circle).xpect_eq("translate(6 5) rotate(90)");
	}

	/// A placement under a state follows it on the terminal, whose cascade
	/// is live.
	#[beet_core::test]
	fn a_gated_placement_follows_its_state() {
		let mut world = world();
		world
			.global_mut()
			.get_mut::<RuleSet>()
			.unwrap()
			.insert_rule(
				Rule::new()
					.with_selector(Selector::AllOf(vec![
						Selector::class("petal"),
						Selector::state(ElementState::Hovered),
					]))
					.with_value(style::properties::InsetTop, Length::Px(0.)),
			);
		let (view, circle) = placed_circle(&mut world, Classes::new(["petal"]));
		raster(&mut world, view).xnot().xpect_contains("transform=");
		world
			.entity_mut(circle)
			.insert(ElementStateMap::with(ElementState::Hovered));
		world.update_local();
		raster(&mut world, view).xpect_contains("transform=\"translate(0 1)\"");
		world.entity_mut(circle).insert(ElementStateMap::default());
		world.update_local();
		raster(&mut world, view).xnot().xpect_contains("transform=");
	}
}
