//! [`SmilWriter`], a picture and its changes written as svg animating
//! itself by SMIL.
use super::*;
use crate::prelude::*;
use core::time::Duration;

/// How an animated svg's numbers are written: at most four decimals with no
/// leading zero, ie `.3333`, a key time with as many more as place it within
/// a tenth of a millisecond, and times in whole milliseconds, all Firefox
/// keeps, written as seconds, ie `1.2`.
pub(crate) struct SmilNumber;

impl SmilNumber {
	/// `number` to four decimals, ie `.5` or `-1.25`.
	pub fn of(number: f32) -> String { Self::rounded(number, 1e4) }

	/// Two numbers apart by a space, ie a translation `1 -.5`.
	pub fn pair(pair: Vec2) -> String {
		format!("{} {}", Self::of(pair.x), Self::of(pair.y))
	}

	/// A scale, one number where both axes agree.
	pub fn scale(scale: Vec2) -> String {
		match Self::of(scale.x) == Self::of(scale.y) {
			true => Self::of(scale.x),
			false => Self::pair(scale),
		}
	}

	/// `share` of `duration` as a key time, to four decimals or as many more
	/// as place it within a tenth of a millisecond.
	pub fn key_time(share: f32, duration: Duration) -> String {
		let tenths = duration.as_secs_f32() * 1e4;
		let scale =
			bevy::math::ops::powf(10., bevy::math::ops::log10(tenths).ceil());
		Self::rounded(share, scale.max(1e4))
	}

	/// `time` as seconds, to the nearest millisecond.
	pub fn seconds(time: Duration) -> String {
		Self::rounded(time.as_secs_f32(), 1e3)
	}

	/// `number` rounded to a `scale`th, its trailing and leading zeros
	/// dropped and a negative zero made plain.
	fn rounded(number: f32, scale: f32) -> String {
		let number = bevy::math::ops::round(number * scale) / scale + 0.;
		let text = number.to_string();
		match text.strip_prefix("0.") {
			Some(rest) => format!(".{rest}"),
			None => match text.strip_prefix("-0.") {
				Some(rest) => format!("-.{rest}"),
				None => text,
			},
		}
	}
}

/// Writes a [`PictureUnion`] and its [`Change`]s as one svg animating itself
/// by SMIL: every element the timeline shows, each change an animation
/// element of its own beginning at its time, beside a still copy of the end,
/// which is what shows unless motion is welcome.
pub(crate) struct SmilWriter<'a> {
	/// Every change, in the order they begin.
	pub changes: &'a [Change],
}

impl SmilWriter<'_> {
	/// The class of the group that moves, shown only where motion is
	/// welcome.
	pub const MOTION: &str = "smil-motion";
	/// The class of the still copy of the end, shown otherwise.
	pub const STILL: &str = "smil-still";
	/// The furthest along a spline's control is written, short of one:
	/// Chromium solves a spline ending upright poorly at its very end,
	/// `CircularIn` reaching .990 of its way there with a control at one,
	/// and .9993 with one here.
	const CONTROL_X: f32 = 0.999;

	/// The sheet showing the moving group only where motion is welcome, so
	/// reduced motion, a terminal and anything reading no `@media` show the
	/// still end.
	pub fn sheet() -> String {
		format!(
			".{motion}{{display:none}}@media(prefers-reduced-motion:no-preference)\
			 {{.{motion}{{display:inline}}.{still}{{display:none}}}}",
			motion = Self::MOTION,
			still = Self::STILL
		)
	}

	/// The outermost `<svg>` of `union`, the moving group and a still copy
	/// of `end` within it.
	///
	/// # Errors
	/// Errors where a change cannot be written as SMIL.
	pub fn write(
		&self,
		union: &PictureUnion,
		end: &PictureTree,
	) -> Result<SvgElement> {
		let root = &union.root;
		let mut svg = SvgElement::new(root.element.tag.clone());
		for (key, value) in Self::kept(&root.element.attributes, true) {
			svg.set(key, value);
		}
		// a file of its own, read outside any page
		if svg.attribute("xmlns").is_none() {
			svg.attributes.insert(
				0,
				("xmlns".into(), "http://www.w3.org/2000/svg".into()),
			);
		}
		// nothing moves: the picture once, as it is
		if self.changes.is_empty() && root.is_still() {
			for child in &end.root.children {
				svg.children.push(Self::still(child, true));
			}
			return svg.xok();
		}
		svg.children.push(
			SvgElement::new("style")
				.with_child(SvgNode::Text(Self::sheet().into()))
				.into(),
		);
		for change in self.of(&root.element, root.start, root.end) {
			svg.children.push(self.animation(change)?.into());
		}
		let mut motion = SvgElement::new("g").with("class", Self::MOTION);
		for child in &root.children {
			motion
				.children
				.extend(self.node(child, root.start, root.end)?);
		}
		let mut still = SvgElement::new("g").with("class", Self::STILL);
		for child in &end.root.children {
			still.children.push(Self::still(child, false));
		}
		svg.with_child(motion).with_child(still).xok()
	}

	/// Each change of `element` between `start` and `end`.
	fn of<'b>(
		&'b self,
		element: &'b PictureElement,
		start: Duration,
		end: Option<Duration>,
	) -> impl Iterator<Item = &'b Change> {
		self.changes.iter().filter(move |change| {
			change.is_of(element) && change.overlaps(start, end)
		})
	}

	/// `attributes` as the animated svg writes them: never a class, since
	/// an element's looks are written in and a page's sheet must not style it
	/// again, and with `ids` only where asked.
	fn kept(
		attributes: &[(SmolStr, String)],
		ids: bool,
	) -> impl Iterator<Item = (SmolStr, String)> {
		attributes
			.iter()
			.filter(move |(key, _)| key != "class" && (ids || key != "id"))
			.cloned()
	}

	/// `node` as it is at the end, with `ids` only where asked, so a still
	/// copy beside the moving group never shadows its ids.
	fn still(node: &PictureNode, ids: bool) -> SvgNode {
		match node {
			PictureNode::Element(element) => {
				let mut written = SvgElement::new(element.tag.clone());
				written.attributes =
					Self::kept(&element.attributes, ids).collect();
				written.children = element
					.children
					.iter()
					.map(|child| Self::still(child, ids))
					.collect();
				written.into()
			}
			PictureNode::Text(text) => SvgNode::Text(text.clone()),
		}
	}

	/// `node` of the moving group, within a parent shown from `start` until
	/// `end`: an element once for each text it shows, each animated and
	/// shown for its span.
	fn node(
		&self,
		node: &UnionNode,
		start: Duration,
		end: Option<Duration>,
	) -> Result<Vec<SvgNode>> {
		let element = match node {
			UnionNode::Text(text) => {
				return vec![SvgNode::Text(text.clone())].xok();
			}
			UnionNode::Element(element) => element,
		};
		self.texts(element)
			.into_iter()
			.map(|(text, shown_from, shown_until)| {
				self.element(
					element,
					text,
					(shown_from, shown_until),
					(start, end),
				)
				.map(SvgNode::from)
			})
			.collect()
	}

	/// The texts `element` shows, each with the span it is shown for: its
	/// own alone where no change sets its text, since SMIL cannot change
	/// text.
	fn texts(
		&self,
		element: &UnionElement,
	) -> Vec<(Option<SmolStr>, Duration, Option<Duration>)> {
		let mut texts = vec![(None, element.start, element.end)];
		for change in self
			.of(&element.element, element.start, element.end)
			.filter(|change| change.level == ChangeLevel::Text)
		{
			let ChangeCurve::Set(text) = &change.curve else {
				continue;
			};
			let Some(last) = texts.last_mut() else {
				continue;
			};
			match last.1 == change.start {
				// a text set as the element is first shown replaces it
				true => last.0 = Some(text.as_str().into()),
				false => {
					last.2 = Some(change.start);
					texts.push((
						Some(text.as_str().into()),
						change.start,
						element.end,
					));
				}
			}
		}
		texts
	}

	/// `element` showing `text`, its own where `None`, for `shown`, within a
	/// parent shown for `parent`, every change of it in that span written:
	/// its attributes' as animations within it, its transform's as levels
	/// about it, and the span as its `display`.
	fn element(
		&self,
		element: &UnionElement,
		text: Option<SmolStr>,
		shown: (Duration, Option<Duration>),
		parent: (Duration, Option<Duration>),
	) -> Result<SvgElement> {
		let mut written = SvgElement::new(element.element.tag.clone());
		written.attributes =
			Self::kept(&element.element.attributes, true).collect();
		let changes = self
			.of(&element.element, shown.0, shown.1)
			.filter(|change| change.level != ChangeLevel::Text)
			.collect::<Vec<_>>();
		for change in changes
			.iter()
			.filter(|change| matches!(change.level, ChangeLevel::Attribute(_)))
		{
			written.children.push(self.animation(change)?.into());
		}
		let mut wrote_text = false;
		for child in &element.children {
			match (child, &text) {
				(UnionNode::Text(_), Some(text)) => {
					if !wrote_text {
						written.children.push(SvgNode::Text(text.clone()));
						wrote_text = true;
					}
				}
				(child, _) => {
					written.children.extend(self.node(child, shown.0, shown.1)?)
				}
			}
		}
		if let (Some(text), false) = (&text, wrote_text) {
			written.children.push(SvgNode::Text(text.clone()));
		}
		let mut written = match element.element.transform {
			Some(transform) => self.levels(written, transform, &changes)?,
			None => written,
		};
		// shown from its time, until its time, before its other children
		let mut displays = Vec::new();
		if shown.0 > parent.0 {
			written.set("display", "none");
			displays.push(Self::display("inline", shown.0).into());
		}
		if let Some(until) = shown.1
			&& parent.1.is_none_or(|parent| until < parent)
		{
			displays.push(Self::display("none", until).into());
		}
		written.children.splice(0..0, displays);
		written.xok()
	}

	/// A `<set>` of `display` to `value` at `time`.
	fn display(value: &str, time: Duration) -> SvgElement {
		SvgElement::new("set")
			.with("attributeName", "display")
			.with("to", value)
			.with("begin", SmilNumber::seconds(time))
	}

	/// `shape` within a `<g>` for each level of its transform that changes,
	/// translate outside rotate outside skew outside scale, since SMIL
	/// multiplies transforms in the order they begin. Unchanging levels are
	/// written as one static transform between, and the innermost changing
	/// level is the shape's own where nothing static lies within it.
	fn levels(
		&self,
		mut shape: SvgElement,
		transform: ShapeTransform,
		changes: &[&Change],
	) -> Result<SvgElement> {
		let is_off_z = changes
			.iter()
			.any(|change| change.level == ChangeLevel::Skew);
		let levels = Self::static_levels(transform, is_off_z);
		let animations = levels
			.iter()
			.map(|(level, _)| {
				changes
					.iter()
					.filter(|change| change.level == *level)
					.map(|change| self.animation(change))
					.collect::<Result<Vec<_>>>()
			})
			.collect::<Result<Vec<_>>>()?;
		let Some(inner) = animations.iter().rposition(|held| !held.is_empty())
		else {
			return Ok(shape);
		};
		shape.remove("transform");
		let within = levels[inner + 1..]
			.iter()
			.filter_map(|(_, written)| written.clone())
			.collect::<Vec<_>>();
		let level = |written: &Option<String>, animations: &[SvgElement]| {
			let mut group = SvgElement::new("g");
			if let Some(written) = written {
				group.set("transform", written.clone());
			}
			group
				.children
				.extend(animations.iter().cloned().map(SvgNode::from));
			group
		};
		let mut current = match within.is_empty() {
			true => {
				if let Some(written) = &levels[inner].1 {
					shape.set("transform", written.clone());
				}
				let mut held = animations[inner]
					.iter()
					.cloned()
					.map(SvgNode::from)
					.collect::<Vec<_>>();
				held.append(&mut shape.children);
				shape.children = held;
				shape
			}
			false => {
				shape.set("transform", within.join(" "));
				level(&levels[inner].1, &animations[inner]).with_child(shape)
			}
		};
		let mut pending = Vec::<String>::new();
		for index in (0..inner).rev() {
			if animations[index].is_empty() {
				if let Some(written) = &levels[index].1 {
					pending.insert(0, written.clone());
				}
				continue;
			}
			if !pending.is_empty() {
				current = SvgElement::new("g")
					.with("transform", pending.join(" "))
					.with_child(current);
				pending.clear();
			}
			current =
				level(&levels[index].1, &animations[index]).with_child(current);
		}
		if !pending.is_empty() {
			current = SvgElement::new("g")
				.with("transform", pending.join(" "))
				.with_child(current);
		}
		current.xok()
	}

	/// Each level of `transform` with its value as a transform function,
	/// `None` where it does nothing: its translation with its placement, then
	/// its turn, a skew where it turns off Z, and its scale.
	fn static_levels(
		transform: ShapeTransform,
		is_off_z: bool,
	) -> Vec<(ChangeLevel, Option<String>)> {
		let placed =
			transform.placed + transform.transform.translation.truncate();
		let translate = (placed != Vec2::ZERO)
			.then(|| format!("translate({})", SmilNumber::pair(placed)));
		if is_off_z {
			let parts =
				LinearParts::of(ShapeElement::projection(&transform.transform));
			return vec![
				(ChangeLevel::Translate, translate),
				(
					ChangeLevel::Rotate,
					(parts.angle != 0.).then(|| {
						format!("rotate({})", SmilNumber::of(parts.angle))
					}),
				),
				(
					ChangeLevel::Skew,
					(parts.skew != 0.).then(|| {
						format!("skewX({})", SmilNumber::of(parts.skew))
					}),
				),
				(ChangeLevel::Scale, Self::scale(parts.scale)),
			];
		}
		let rotate =
			match ShapeElement::angle_about_z(transform.transform.rotation) {
				Some(angle) => (angle != 0.)
					.then(|| format!("rotate({})", SmilNumber::of(angle))),
				// a still turn off Z, its projection with no scale
				None => {
					let linear = ShapeElement::projection(
						&Transform::from_rotation(transform.transform.rotation),
					);
					format!(
						"matrix({} {} {} {} 0 0)",
						SmilNumber::of(linear.x_axis.x),
						SmilNumber::of(linear.x_axis.y),
						SmilNumber::of(linear.y_axis.x),
						SmilNumber::of(linear.y_axis.y)
					)
					.xsome()
				}
			};
		vec![
			(ChangeLevel::Translate, translate),
			(ChangeLevel::Rotate, rotate),
			(
				ChangeLevel::Scale,
				Self::scale(transform.transform.scale.truncate()),
			),
		]
	}

	/// `scale(..)`, `None` for none.
	fn scale(scale: Vec2) -> Option<String> {
		(scale != Vec2::ONE)
			.then(|| format!("scale({})", SmilNumber::scale(scale)))
	}

	/// The animation element of `change`: a `<set>` or an `<animate>` of an
	/// attribute, an `<animateTransform>` of a level of a shape's transform,
	/// each beginning at its time with its start written, so a change taking
	/// over one still moving never eases from it.
	///
	/// # Errors
	/// Errors where a raw `transform` changes between two lists of other
	/// functions, which no one animation says.
	fn animation(&self, change: &Change) -> Result<SvgElement> {
		let (kind, curve) = match &change.level {
			ChangeLevel::Attribute(name) if name == "transform" => {
				Self::transform_attribute(&change.curve)?
			}
			ChangeLevel::Attribute(name) => {
				(Animated::Attribute(name.clone()), change.curve.clone())
			}
			ChangeLevel::Translate => {
				(Animated::Transform("translate"), change.curve.clone())
			}
			ChangeLevel::Rotate => {
				(Animated::Transform("rotate"), change.curve.clone())
			}
			ChangeLevel::Skew => {
				(Animated::Transform("skewX"), change.curve.clone())
			}
			ChangeLevel::Scale => {
				(Animated::Transform("scale"), change.curve.clone())
			}
			ChangeLevel::Text => {
				bevybail!("a text is shown, never animated")
			}
		};
		let begin = SmilNumber::seconds(change.start);
		// at least a millisecond, since SMIL drops an ease of none
		let duration =
			SmilNumber::seconds(change.duration.max(Duration::from_millis(1)));
		let element = match (&kind, curve) {
			(Animated::Attribute(name), ChangeCurve::Set(value)) => {
				return SvgElement::new("set")
					.with("attributeName", name.clone())
					.with("to", value)
					.with("begin", begin)
					.xok();
			}
			// a transform held from its time on, as a `<set>` holds a value
			(Animated::Transform(kind), ChangeCurve::Set(value)) => {
				return SvgElement::new("animateTransform")
					.with("attributeName", "transform")
					.with("type", *kind)
					.with("values", value)
					.with("begin", begin)
					.xok();
			}
			(
				kind,
				ChangeCurve::Ease {
					times,
					values,
					splines,
				},
			) => {
				let mut element =
					kind.element().with("values", values.join(";"));
				match splines {
					Some(splines) => {
						element.set(
							"keyTimes",
							Self::list(&times, change.duration),
						);
						element.set("calcMode", "spline");
						element.set(
							"keySplines",
							splines
								.iter()
								.map(|controls| {
									controls
										.map(|control| {
											Vec2::new(
												control.x.min(Self::CONTROL_X),
												control.y,
											)
											.xmap(SmilNumber::pair)
										})
										.join(" ")
								})
								.collect::<Vec<_>>()
								.join(";"),
						);
					}
					None if values.len() > 2 => {
						element.set(
							"keyTimes",
							Self::list(&times, change.duration),
						);
					}
					None => {}
				}
				element
			}
			(kind, ChangeCurve::Steps { mut times, values }) => {
				// a jump as it ends is half a millisecond early, since
				// Chromium samples the last interval at the end itself, and
				// a discrete animation's last key time need not be one
				let several = times.len() > 1;
				if let Some(last) = times.last_mut()
					&& *last == 1. && several
				{
					*last = 1. - 0.5 / (change.duration.as_secs_f32() * 1e3);
				}
				kind.element()
					.with("values", values.join(";"))
					.with("keyTimes", Self::list(&times, change.duration))
					.with("calcMode", "discrete")
			}
		};
		element
			.with("begin", begin)
			.with("dur", duration)
			.with("fill", "freeze")
			.xok()
	}

	/// Key times of a change lasting `duration`, apart by `;`.
	fn list(times: &[f32], duration: Duration) -> String {
		times
			.iter()
			.map(|time| SmilNumber::key_time(*time, duration))
			.collect::<Vec<_>>()
			.join(";")
	}

	/// A raw `transform` attribute changing as one function, its arguments
	/// eased as an `<animateTransform>` of that function's type.
	fn transform_attribute(
		curve: &ChangeCurve,
	) -> Result<(Animated, ChangeCurve)> {
		let values = match curve {
			ChangeCurve::Set(value) => vec![value.clone()],
			ChangeCurve::Ease { values, .. }
			| ChangeCurve::Steps { values, .. } => values.clone(),
		};
		let mut kind = None::<&'static str>;
		let mut arguments = Vec::with_capacity(values.len());
		for value in &values {
			let parsed = Self::one_function(value).ok_or_else(|| {
				bevyhow!(
					"changes `transform` to `{value}`, which is no one function, \
					 so no one animation says it: change a shape's `Transform`"
				)
			})?;
			if kind.is_some_and(|kind| kind != parsed.0) {
				bevybail!(
					"changes `transform` between two functions, which no one \
					 animation says: change a shape's `Transform`"
				);
			}
			kind = Some(parsed.0);
			arguments.push(parsed.1);
		}
		let kind = Animated::Transform(kind.unwrap_or("translate"));
		let curve = match curve {
			ChangeCurve::Set(_) => ChangeCurve::Set(arguments.remove(0)),
			ChangeCurve::Ease { times, splines, .. } => ChangeCurve::Ease {
				times: times.clone(),
				values: arguments,
				splines: splines.clone(),
			},
			ChangeCurve::Steps { times, .. } => ChangeCurve::Steps {
				times: times.clone(),
				values: arguments,
			},
		};
		(kind, curve).xok()
	}

	/// `value` read as one transform function, its type and its arguments
	/// apart by spaces, `None` where it is not one function `animateTransform`
	/// eases.
	fn one_function(value: &str) -> Option<(&'static str, String)> {
		let (name, rest) = value.trim().split_once('(')?;
		let arguments = rest.strip_suffix(')')?;
		if arguments.contains('(') {
			return None;
		}
		let kind = ["translate", "scale", "rotate", "skewX", "skewY"]
			.into_iter()
			.find(|kind| *kind == name.trim())?;
		let arguments = arguments
			.split(|ch: char| ch == ',' || ch.is_whitespace())
			.filter(|argument| !argument.is_empty())
			.collect::<Vec<_>>()
			.join(" ");
		(kind, arguments).xsome()
	}
}

/// What an animation element animates.
enum Animated {
	/// An attribute, by `<animate>`.
	Attribute(SmolStr),
	/// A transform of this type, by `<animateTransform>`.
	Transform(&'static str),
}

impl Animated {
	/// The animation element, naming what it animates.
	fn element(&self) -> SvgElement {
		match self {
			Self::Attribute(name) => {
				SvgElement::new("animate").with("attributeName", name.clone())
			}
			Self::Transform(kind) => SvgElement::new("animateTransform")
				.with("attributeName", "transform")
				.with("type", *kind),
		}
	}
}
