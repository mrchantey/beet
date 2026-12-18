//! [`CssWriter`], a picture and its changes written as svg animating itself
//! by css keyframes.
use super::*;
use crate::prelude::*;
use beet_ui::style::AsCssValue;
use core::time::Duration;

/// Writes a [`PictureUnion`] and its [`Change`]s as one svg animating itself
/// by css: every element the timeline shows, its plain attributes the end, so
/// reduced motion, a terminal and anything reading no `@media` show the
/// finished picture, and each change a keyframes animation of its own, listed
/// on its element in the order they begin and applied only where motion is
/// welcome.
///
/// Every class and keyframes name it writes begins with a digest of the
/// file, and nothing is selected by id or bare element, so it is safe
/// inline: two different files on one page never take each other's rules.
pub(crate) struct CssWriter<'a> {
	/// Every change, in the order they begin.
	pub changes: ChangeList<'a>,
}

impl CssWriter<'_> {
	/// The outermost `<svg>` of `union`, its plain attributes those of `end`.
	///
	/// # Errors
	/// Errors where a change cannot be written as css, ie of a `viewBox`.
	pub fn write(
		&self,
		union: &PictureUnion,
		end: &PictureTree,
	) -> Result<SvgElement> {
		// names are a digest of the file, so it is first written with none
		let draft = CssFile::new(self.changes, end, "").write(union)?;
		let digest = digest_ext::stable_id(draft.write().as_bytes());
		let prefix = format!("v{}", &digest[..7]);
		CssFile::new(self.changes, end, &prefix).write(union)
	}
}

/// One css file being written: its elements, and the rules and keyframes
/// they gather, each named under its prefix.
struct CssFile<'a> {
	changes: ChangeList<'a>,
	/// The picture at its end, read for each element still shown there.
	end: &'a PictureTree,
	/// What every class and keyframes name begins with.
	prefix: String,
	/// Rules applying whatever the motion, which only a reader of `@media`
	/// reads: a themed paint, or a moving shape's transform as css's parts.
	looks: Vec<String>,
	/// Rules applying only where motion is welcome: each element's
	/// animations, and its `display` where the end hides it.
	motion: Vec<String>,
	/// Every keyframes rule's body beside its name, one per distinct body.
	keyframes: Vec<(String, String)>,
	/// The classes named so far.
	classes: usize,
}

/// One css animation of one property of an element.
struct CssAnimation {
	/// The property it animates, ie `fill` or `translate`.
	property: SmolStr,
	/// When it begins.
	start: Duration,
	/// How long it runs, zero for a set.
	duration: Duration,
	/// Its keyframes' name.
	name: String,
	/// Its timing function, ie `linear`.
	timing: String,
	/// The value it shows as it begins, `None` for a set or an ease jumping
	/// as it begins, each showing another, so the value before it is held
	/// until it begins.
	first: Option<String>,
}

/// A [`CssAnimation`] beside the value its property shows before it, as
/// first shown, and its plain value, as it ends.
struct Holding {
	animation: CssAnimation,
	before: String,
	plain: String,
}

impl CssAnimation {
	/// Its `animation` entry, filling as `fill` says, ie `forwards`.
	fn shorthand(&self, fill: &str) -> String {
		format!(
			"{} {} {} {} {fill}",
			self.name,
			SvgNumber::millis(self.duration),
			self.timing,
			SvgNumber::millis(self.start),
		)
	}
}

/// How css writes a value of an svg attribute.
#[derive(Debug, Clone, Copy, PartialEq)]
enum CssKind {
	/// Each number a length in user units, ie `r:.5px`.
	Length,
	/// As written, eased, ie a paint or an opacity.
	Plain,
	/// As written, a keyword that steps, ie `stroke-linecap`.
	Discrete,
	/// Path data, ie `d:path("M0 0L1 1")`.
	Path,
	/// A polygon's or polyline's points, written as the path that draws
	/// them, closed for a polygon.
	Points { closed: bool },
	/// A transform of one function, its lengths in `px` and its angles in
	/// `deg`.
	Transform,
}

impl CssKind {
	/// The css property the attribute `name` of a `tag` element is, and how
	/// its value is written, `None` where css has none, ie `viewBox`, or for
	/// a `<line>`'s ends.
	fn of(tag: &str, name: &str) -> Option<(SmolStr, Self)> {
		let kind = match name {
			"points" => Self::Points {
				closed: tag == "polygon",
			},
			"d" => Self::Path,
			"transform" => Self::Transform,
			"cx" | "cy" | "r" | "rx" | "ry" | "x" | "y" | "width"
			| "height" | "stroke-width" | "stroke-dashoffset"
			| "stroke-dasharray" | "font-size" => Self::Length,
			"fill" | "stroke" | "color" | "stop-color" | "flood-color"
			| "lighting-color" | "opacity" | "fill-opacity"
			| "stroke-opacity" | "stroke-miterlimit" | "stop-opacity"
			| "flood-opacity" => Self::Plain,
			"fill-rule"
			| "clip-rule"
			| "stroke-linecap"
			| "stroke-linejoin"
			| "text-anchor"
			| "font-family"
			| "font-weight"
			| "font-style"
			| "dominant-baseline"
			| "visibility"
			| "display"
			| "paint-order"
			| "font-optical-sizing" => Self::Discrete,
			_ => return None,
		};
		let property = match kind {
			Self::Points { .. } => "d",
			_ => name,
		};
		(SmolStr::new(property), kind).xsome()
	}

	/// `value` as css writes it.
	///
	/// # Errors
	/// Errors where a transform is no one function css says.
	fn write(&self, value: &str) -> Result<String> {
		match self {
			Self::Plain | Self::Discrete => value.to_string(),
			Self::Length => value
				.split(|ch: char| ch == ',' || ch.is_whitespace())
				.filter(|part| !part.is_empty())
				.map(|part| match part.parse::<f32>() {
					Ok(_) => format!("{part}px"),
					Err(_) => part.to_string(),
				})
				.collect::<Vec<_>>()
				.join(" "),
			Self::Path => format!("path(\"{value}\")"),
			Self::Points { closed } => {
				format!("path(\"{}\")", Self::points_path(value, *closed))
			}
			Self::Transform => Self::transform(value)?,
		}
		.xok()
	}

	/// Points, ie `0,0 1,0 1,1`, as the path that draws them, every one
	/// written alike, so two of one count morph.
	fn points_path(points: &str, closed: bool) -> String {
		let numbers = points
			.split(|ch: char| ch == ',' || ch.is_whitespace())
			.filter(|part| !part.is_empty())
			.collect::<Vec<_>>();
		let mut path = numbers
			.chunks(2)
			.enumerate()
			.map(|(index, pair)| {
				let command = if index == 0 { "M" } else { "L" };
				format!("{command}{}", pair.join(" "))
			})
			.collect::<String>();
		if closed {
			path.push('Z');
		}
		path
	}

	/// A raw `transform` of one function as css writes it, ie `translate(1
	/// 2)` as `translate(1px,2px)`.
	///
	/// # Errors
	/// Errors where it is no one function css says the same.
	fn transform(value: &str) -> Result<String> {
		let refused = || {
			bevyhow!(
				"changes `transform` to `{value}`, which css says only as one \
				 translate, rotate without a center, scale or skew: change a \
				 shape's `Transform`"
			)
		};
		let (kind, arguments) =
			SmilWriter::one_function(value).ok_or_else(refused)?;
		let arguments = arguments.split(' ').collect::<Vec<_>>();
		let with = |unit: &str| {
			arguments
				.iter()
				.map(|argument| format!("{argument}{unit}"))
				.collect::<Vec<_>>()
				.join(",")
		};
		match (kind, arguments.len()) {
			("translate", _) => format!("translate({})", with("px")),
			("rotate", 1) => format!("rotate({})", with("deg")),
			("scale", _) => format!("scale({})", with("")),
			("skewX" | "skewY", _) => format!("{kind}({})", with("deg")),
			_ => return Err(refused()),
		}
		.xok()
	}
}

impl<'a> CssFile<'a> {
	/// A file of `changes` ending at `end`, its names under `prefix`.
	fn new(
		changes: ChangeList<'a>,
		end: &'a PictureTree,
		prefix: &str,
	) -> Self {
		Self {
			changes,
			end,
			prefix: prefix.into(),
			looks: default(),
			motion: default(),
			keyframes: default(),
			classes: 0,
		}
	}

	/// The outermost `<svg>`, its sheet first where it writes one.
	fn write(mut self, union: &PictureUnion) -> Result<SvgElement> {
		let root = &union.root;
		let span = (root.start, root.end);
		let mut svg = self.element(root, None, span, span)?;
		// a file of its own, read outside any page
		if svg.attribute("xmlns").is_none() {
			svg.attributes.insert(
				0,
				("xmlns".into(), "http://www.w3.org/2000/svg".into()),
			);
		}
		if let Some(sheet) = self.sheet() {
			svg.children.insert(
				0,
				SvgElement::new("style")
					.with_child(SvgNode::Text(sheet.into()))
					.into(),
			);
		}
		svg.xok()
	}

	/// The sheet: the looks for a reader of `@media`, which `resvg` is not,
	/// then the motion where it is welcome, then the keyframes, `None` where
	/// it holds nothing.
	fn sheet(&self) -> Option<String> {
		let mut sheet = String::new();
		if !self.looks.is_empty() {
			sheet.push_str(&format!("@media all{{{}}}", self.looks.concat()));
		}
		if !self.motion.is_empty() {
			sheet.push_str(&format!(
				"@media(prefers-reduced-motion:no-preference){{{}}}",
				self.motion.concat()
			));
		}
		for (body, name) in &self.keyframes {
			sheet.push_str(&format!("@keyframes {name}{{{body}}}"));
		}
		(!sheet.is_empty()).then_some(sheet)
	}

	/// The next class.
	fn class(&mut self) -> String {
		self.classes += 1;
		format!("{}-{}", self.prefix, self.classes)
	}

	/// The name of the keyframes `body`, one per distinct body.
	fn keyframes(&mut self, body: String) -> String {
		if let Some((_, name)) =
			self.keyframes.iter().find(|(held, _)| *held == body)
		{
			return name.clone();
		}
		let name = format!("{}-k{}", self.prefix, self.keyframes.len() + 1);
		self.keyframes.push((body, name.clone()));
		name
	}

	/// `node` within a parent shown from `start` until `end`: an element once
	/// for each text it shows, each shown for its span.
	fn node(
		&mut self,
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
		let mut written = Vec::new();
		for (text, shown_from, shown_until) in self.changes.texts(element) {
			written.push(
				self.element(
					element,
					text,
					(shown_from, shown_until),
					(start, end),
				)?
				.into(),
			);
		}
		written.xok()
	}

	/// `element` showing `text`, its own where `None`, for `shown`, within a
	/// parent shown for `parent`: its plain attributes as it ends, its
	/// themed looks and moving transform as rules, each change of it in that
	/// span an animation, and that span its `visibility`.
	fn element(
		&mut self,
		element: &UnionElement,
		text: Option<SmolStr>,
		shown: (Duration, Option<Duration>),
		parent: (Duration, Option<Duration>),
	) -> Result<SvgElement> {
		let first = &element.element;
		let changes = self
			.changes
			.of(first, shown.0, shown.1)
			.filter(|change| change.level != ChangeLevel::Text)
			.collect::<Vec<_>>();
		// shown until the end, it ends as the end shows it
		let ended = match shown.1 {
			None => self.end.root.find_identity(&first.identity),
			Some(_) => None,
		}
		.unwrap_or(first);
		let hidden_at_end = shown
			.1
			.is_some_and(|until| parent.1.is_none_or(|parent| until < parent));
		let is_path = changes.iter().any(|change| {
			change.level == ChangeLevel::Attribute("points".into())
		});

		// 1. its plain attributes, each themed paint a look
		let mut written = SvgElement::new(match is_path {
			true => "path".into(),
			false => first.tag.clone(),
		});
		let mut looks = Vec::new();
		for (key, value) in
			ended.attributes.iter().filter(|(key, _)| key != "class")
		{
			let (key, value) = match (is_path, key.as_str()) {
				(true, "points") => (
					"d".into(),
					CssKind::points_path(value, first.tag == "polygon"),
				),
				_ => (key.clone(), value.clone()),
			};
			// a themed paint is its fallback where no theme reaches it
			let plain = Paint::resolve_text(&value, &|_| None);
			if plain != value {
				looks.push(format!("{key}:{value}"));
			}
			written.set(key, plain);
		}

		// 2. its animations, a moving transform's levels as css's parts, a
		// turn off Z within a group translating it
		let mut animations = Vec::new();
		let mut translating = None;
		if let (Some(from), Some(to)) = (first.transform, ended.transform)
			&& changes.iter().any(|change| change.level.is_transform())
		{
			let is_off_z = changes
				.iter()
				.any(|change| change.level == ChangeLevel::Skew);
			looks.push(Self::transform_looks(to, is_off_z));
			let mut moving = self.transform((from, to), &changes, is_off_z)?;
			if is_off_z {
				let (translations, turns) =
					moving.into_iter().partition::<Vec<_>, _>(|holding| {
						holding.animation.property == "translate"
					});
				moving = turns;
				translating = self.translating(to, translations)?.xsome();
				written.set("transform", TransformParts::linear_attribute(to));
			}
			animations.extend(moving);
		}
		for change in &changes {
			if let ChangeLevel::Attribute(name) = &change.level {
				animations.push(self.attribute(first, ended, name, change)?);
			}
		}
		let mut listed = self.listed(animations)?;

		// 3. shown from its time, until its time
		if shown.0 > parent.0 {
			let hidden = self.hidden();
			listed.push((
				Duration::ZERO,
				format!("{hidden} {} linear 0ms", SvgNumber::millis(shown.0)),
			));
		}
		if hidden_at_end && let Some(until) = shown.1 {
			let hidden = self.hidden();
			written.set("display", "none");
			listed.push((
				until,
				format!(
					"{hidden} 0ms linear {} forwards",
					SvgNumber::millis(until)
				),
			));
		}
		if !looks.is_empty() || !listed.is_empty() {
			let class = self.class();
			written.set("class", class.clone());
			if !looks.is_empty() {
				self.looks.push(format!(".{class}{{{}}}", looks.join(";")));
			}
			if !listed.is_empty() {
				let display = match hidden_at_end {
					true => "display:inline;",
					false => "",
				};
				self.motion.push(format!(
					".{class}{{{display}animation:{}}}",
					Self::animation_list(listed)
				));
			}
		}

		// 4. its children, its text the one it shows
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
		match translating {
			Some(group) => group.with_child(written),
			None => written,
		}
		.xok()
	}

	/// The `<g>` translating a shape turning off Z to its end `to`, by
	/// `translations`. Its turn is a `transform` on the shape alone, since
	/// Chromium drops an element's own `translate` while a `transform`
	/// animation fills backward, so SMIL's levels outside one another serve
	/// css too.
	fn translating(
		&mut self,
		to: ShapeTransform,
		translations: Vec<Holding>,
	) -> Result<SvgElement> {
		let translate = TransformParts::of(to).translate;
		let mut group = SvgElement::new("g");
		if translate != TransformParts::NONE_TRANSLATE {
			group.set("transform", format!("translate({translate})"));
		}
		let listed = self.listed(translations)?;
		if !listed.is_empty() {
			let class = self.class();
			group.set("class", class.clone());
			self.looks.push(format!(
				".{class}{{transform-origin:0 0;translate:{};transform:none}}",
				TransformParts::translate(&translate)?
			));
			self.motion.push(format!(
				".{class}{{animation:{}}}",
				Self::animation_list(listed)
			));
		}
		group.xok()
	}

	/// An element's `animation` list of `listed`, in the order they begin.
	fn animation_list(mut listed: Vec<(Duration, String)>) -> String {
		listed.sort_by_key(|(start, _)| *start);
		listed
			.into_iter()
			.map(|(_, animation)| animation)
			.collect::<Vec<_>>()
			.join(",")
	}

	/// The keyframes hiding an element while it runs.
	fn hidden(&mut self) -> String {
		self.keyframes("from,to{visibility:hidden}".into())
	}

	/// Each of `animations` as an element lists them, each with its start:
	/// in the order they begin, since of two moving one property the later
	/// listed wins whatever its delay. Before the first of each property its
	/// value as first shown shows: its plain value where that is it, else the
	/// first animation filling backward with its start where that is it,
	/// else a hold of it until the first begins.
	fn listed(
		&mut self,
		mut animations: Vec<Holding>,
	) -> Result<Vec<(Duration, String)>> {
		animations.sort_by_key(|holding| holding.animation.start);
		let mut seen = Vec::<SmolStr>::new();
		let mut listed = Vec::new();
		for Holding {
			animation,
			before,
			plain,
		} in animations
		{
			if seen.contains(&animation.property) || plain == before {
				listed.push((animation.start, animation.shorthand("forwards")));
				seen.push(animation.property.clone());
				continue;
			}
			seen.push(animation.property.clone());
			let filled = animation.start.is_zero()
				|| animation.first.as_deref() == Some(before.as_str());
			if filled {
				listed.push((animation.start, animation.shorthand("both")));
				continue;
			}
			let hold = self.keyframes(format!(
				"from,to{{{}:{before}}}",
				animation.property
			));
			listed.push((
				Duration::ZERO,
				format!(
					"{hold} {} linear 0ms",
					SvgNumber::millis(animation.start)
				),
			));
			listed.push((animation.start, animation.shorthand("forwards")));
		}
		listed.xok()
	}

	/// The animation of the attribute `name` of `element` by `change`, beside
	/// the value it shows as first shown and the plain value `ended` shows.
	///
	/// # Errors
	/// Errors where css has no property for the attribute, ie `viewBox`.
	fn attribute(
		&mut self,
		element: &PictureElement,
		ended: &PictureElement,
		name: &str,
		change: &Change,
	) -> Result<Holding> {
		let (property, kind) =
			CssKind::of(&element.tag, name).ok_or_else(|| {
				bevyhow!(
					"changes `{name}` of a `<{}>` at {:?}, which css cannot \
					 animate: write the SMIL form (`SvgAnimation::Smil`)",
					element.tag,
					change.start
				)
			})?;
		// an absent attribute shows its property's initial value
		let value = |element: &PictureElement| {
			element
				.attributes
				.iter()
				.find(|(key, _)| key == name)
				.map(|(_, value)| kind.write(value))
				.transpose()
				.map(|value| value.unwrap_or_else(|| "initial".into()))
		};
		let curve = change.curve.try_map(|value| kind.write(value))?;
		let discrete = kind == CssKind::Discrete;
		Holding {
			animation: self.animation(property, change, &curve, discrete)?,
			before: value(element)?,
			plain: value(ended)?,
		}
		.xok()
	}

	/// The animations of a shape's transform from `from` to `to`, its levels
	/// as css's `translate`, `rotate` and `scale` about its origin, or a turn
	/// off Z read densely as one `transform` of a turn, a skew and a scale.
	fn transform(
		&mut self,
		(from, to): (ShapeTransform, ShapeTransform),
		changes: &[&Change],
		is_off_z: bool,
	) -> Result<Vec<Holding>> {
		let (from, to) = (TransformParts::of(from), TransformParts::of(to));
		let mut animations = Vec::new();
		for change in
			changes.iter().filter(|change| change.level.is_transform())
		{
			let (property, curve) = match &change.level {
				ChangeLevel::Translate => (
					"translate",
					change.curve.try_map(TransformParts::translate)?,
				),
				ChangeLevel::Rotate if !is_off_z => {
					("rotate", change.curve.try_map(TransformParts::rotate)?)
				}
				ChangeLevel::Scale if !is_off_z => {
					("scale", change.curve.clone())
				}
				// a turn off Z is one `transform`, gathered at its turn
				ChangeLevel::Rotate => {
					("transform", Self::off_z(change, changes)?)
				}
				_ => continue,
			};
			animations.push(Holding {
				animation: self.animation(
					property.into(),
					change,
					&curve,
					false,
				)?,
				before: from.css(property)?,
				plain: to.css(property)?,
			});
		}
		animations.xok()
	}

	/// The turn off Z `rotate` begins, read densely beside its skew and its
	/// scale, as one `transform` of the three at each read.
	fn off_z(rotate: &Change, changes: &[&Change]) -> Result<ChangeCurve> {
		let alongside = |level: ChangeLevel| {
			changes
				.iter()
				.find(|change| {
					change.level == level
						&& change.start == rotate.start
						&& change.duration == rotate.duration
				})
				.map(|change| Self::values(&change.curve))
				.ok_or_else(|| bevyhow!("turns off Z with no {level:?} read"))
		};
		let (skews, scales) = (
			alongside(ChangeLevel::Skew)?,
			alongside(ChangeLevel::Scale)?,
		);
		let mut index = 0;
		rotate.curve.try_map(|angle| {
			let (skew, scale) = (&skews[index], &scales[index]);
			index += 1;
			format!(
				"rotate({angle}deg) skewX({skew}deg) scale({})",
				scale.replace(' ', ",")
			)
			.xok()
		})
	}

	/// Every value `curve` holds, in order.
	fn values(curve: &ChangeCurve) -> Vec<String> {
		let mut values = Vec::new();
		let _ = curve.try_map(|value| {
			values.push(value.to_string());
			value.to_string().xok()
		});
		values
	}

	/// The looks of a moving shape at its end `to`: its transform as css's
	/// parts about its origin, the attribute's place, since css's
	/// `translate`, `rotate` and `scale` apply before a `transform`. A turn
	/// off Z is its linear part alone, a group translating it.
	fn transform_looks(to: ShapeTransform, is_off_z: bool) -> String {
		let parts = TransformParts::of(to);
		let mut looks = vec!["transform-origin:0 0".to_string()];
		if !is_off_z && parts.translate != TransformParts::NONE_TRANSLATE {
			looks.push(format!(
				"translate:{}",
				TransformParts::translate(&parts.translate).unwrap_or_default()
			));
		}
		match is_off_z || parts.about_z.is_none() {
			true => looks.push(format!("transform:{}", parts.linear)),
			false => {
				looks.push("transform:none".into());
				if parts.rotate != "0" {
					looks.push(format!(
						"rotate:{}",
						TransformParts::rotate(&parts.rotate)
							.unwrap_or_default()
					));
				}
				if parts.scale != "1" {
					looks.push(format!("scale:{}", parts.scale));
				}
			}
		}
		looks.join(";")
	}

	/// The animation of `property` by `change`, its values `curve` as css
	/// writes them, each stepping where `discrete`.
	///
	/// # Errors
	/// Errors where an ease has no css form.
	fn animation(
		&mut self,
		property: SmolStr,
		change: &Change,
		curve: &ChangeCurve,
		discrete: bool,
	) -> Result<CssAnimation> {
		let keyframe = |at: &str, value: &str, timing: Option<String>| {
			let timing = timing
				.map(|timing| format!(";animation-timing-function:{timing}"))
				.unwrap_or_default();
			format!("{at}{{{property}:{value}{timing}}}")
		};
		let at = |share: f32| match share {
			0. => "from".to_string(),
			1. => "to".to_string(),
			_ => SvgNumber::percent(share, change.duration),
		};
		let stepped = |timing: String| match discrete {
			true => "step-end".to_string(),
			false => timing,
		};
		// at least a millisecond, as SMIL's, an ease of none being a set
		let eased = change.duration.max(Duration::from_millis(1));
		let (body, timing, duration, first) = match curve {
			ChangeCurve::Set(value) => (
				keyframe("to", value, None),
				"linear".to_string(),
				Duration::ZERO,
				None,
			),
			ChangeCurve::Timed { from, to, ease } => (
				[keyframe("from", from, None), keyframe("to", to, None)]
					.concat(),
				stepped(ease.as_css_value()?.to_string()),
				eased,
				// one jumping as it begins never shows `from`, and a backward
				// fill shows it at the very start in Chromium
				match ease {
					EaseFunction::Steps(_, JumpAt::Start | JumpAt::Both) => {
						None
					}
					_ => Some(from.clone()),
				},
			),
			ChangeCurve::Ease {
				times,
				values,
				splines,
			} => {
				let timings = (0..times.len())
					.map(|index| {
						splines
							.as_ref()
							.and_then(|splines| splines.get(index))
							.map(Self::bezier)
							.unwrap_or_else(|| "linear".into())
							.xmap(stepped)
					})
					.collect::<Vec<_>>();
				match times.len() {
					// two keyframes, timed by the animation itself
					2 => (
						[
							keyframe("from", &values[0], None),
							keyframe("to", &values[1], None),
						]
						.concat(),
						timings[0].clone(),
						eased,
						Some(values[0].clone()),
					),
					_ => (
						times
							.iter()
							.zip(values)
							.zip(timings)
							.enumerate()
							.map(|(index, ((time, value), timing))| {
								let last = index + 1 == times.len();
								keyframe(
									&at(*time),
									value,
									(!last && timing != "linear")
										.then_some(timing),
								)
							})
							.collect(),
						stepped("linear".into()),
						eased,
						values.first().cloned(),
					),
				}
			}
			ChangeCurve::Steps { times, values } => (
				times
					.iter()
					.zip(values)
					.map(|(time, value)| keyframe(&at(*time), value, None))
					.collect(),
				"step-end".to_string(),
				eased,
				values.first().cloned(),
			),
		};
		CssAnimation {
			property,
			start: change.start,
			duration,
			name: self.keyframes(body),
			timing,
			first,
		}
		.xok()
	}

	/// A bezier piece's controls as css's `cubic-bezier`, its times held
	/// within zero to one as css requires.
	fn bezier(controls: &[Vec2; 2]) -> String {
		let [first, second] = controls.map(|control| {
			format!(
				"{},{}",
				SvgNumber::of(control.x.clamp(0., 1.)),
				SvgNumber::of(control.y)
			)
		});
		format!("cubic-bezier({first},{second})")
	}
}

/// A shape's transform as each css part writes it, ie a translation `1 -.5`.
struct TransformParts {
	/// Its translation with its placement, `x y`.
	translate: String,
	/// Its turn about Z in degrees, `0` off Z.
	rotate: String,
	/// Its scale, one number where both axes agree.
	scale: String,
	/// Its turn and scale as one `transform` of a turn, a skew and a scale,
	/// as a turn off Z is read.
	linear: String,
	/// Its turn about Z, `None` off Z.
	about_z: Option<f32>,
}

impl TransformParts {
	/// The translation of none.
	const NONE_TRANSLATE: &str = "0 0";

	/// The parts of `transform`.
	fn of(transform: ShapeTransform) -> Self {
		let about_z = ShapeElement::angle_about_z(transform.transform.rotation);
		let parts =
			LinearParts::of(ShapeElement::projection(&transform.transform));
		Self {
			translate: SvgNumber::pair(
				transform.placed + transform.transform.translation.truncate(),
			),
			rotate: SvgNumber::of(about_z.unwrap_or_default()),
			scale: SvgNumber::scale(transform.transform.scale.truncate()),
			linear: format!(
				"rotate({}deg) skewX({}deg) scale({})",
				SvgNumber::of(parts.angle),
				SvgNumber::of(parts.skew),
				SvgNumber::scale(parts.scale).replace(' ', ",")
			),
			about_z,
		}
	}

	/// The value of the css part `property`, ie `translate:.4px .4px`'s.
	///
	/// # Errors
	/// Errors for a property no part is.
	fn css(&self, property: &str) -> Result<String> {
		match property {
			"translate" => Self::translate(&self.translate),
			"rotate" => Self::rotate(&self.rotate),
			"scale" => self.scale.clone().xok(),
			"transform" => self.linear.clone().xok(),
			other => bevybail!("`{other}` is no part of a transform"),
		}
	}

	/// The attribute of the linear part of `transform`, its turn and scale
	/// with no translation, ie `matrix(1 0 0 .5 0 0)`.
	fn linear_attribute(transform: ShapeTransform) -> String {
		let linear = ShapeElement::projection(&transform.transform);
		format!(
			"matrix({} {} {} {} 0 0)",
			SvgNumber::of(linear.x_axis.x),
			SvgNumber::of(linear.x_axis.y),
			SvgNumber::of(linear.y_axis.x),
			SvgNumber::of(linear.y_axis.y)
		)
	}

	/// A translation `x y` as css's, `xpx ypx`.
	fn translate(value: &str) -> Result<String> {
		value
			.split(' ')
			.map(|part| format!("{part}px"))
			.collect::<Vec<_>>()
			.join(" ")
			.xok()
	}

	/// A turn in degrees as css's, `90deg`.
	fn rotate(value: &str) -> Result<String> { format!("{value}deg").xok() }
}

impl ChangeLevel {
	/// Whether it is a level of a shape's transform.
	fn is_transform(&self) -> bool {
		matches!(
			self,
			Self::Translate | Self::Rotate | Self::Skew | Self::Scale
		)
	}
}
