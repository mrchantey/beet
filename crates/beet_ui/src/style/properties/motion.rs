//! Motion properties: transform, transition and animation timing.
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;
// the css value, not bevy's component of the same name
use crate::style::Transform;

canonical_property!(
	TransformProp,
	Transform,
	TokenInheritance::NotInherited,
	"transform"
);

css_property!(
	TransitionDurationProp,
	Duration,
	TokenInheritance::NotInherited,
	"transition-duration"
);

// Easing for style transitions; pairs with `TransitionDurationProp` to drive
// the charcell `VisualTransition` (see `style::animate`).
css_property!(
	TransitionEaseProp,
	EaseFunction,
	TokenInheritance::NotInherited,
	"transition-timing-function"
);

css_property!(
	AnimationDurationProp,
	Duration,
	TokenInheritance::NotInherited,
	"animation-duration"
);

css_property!(MotionProps, Motion, "duration", "timing-function");

/// The css of each property this module declares.
#[cfg(feature = "css")]
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(TransitionDurationProp)
		.insert(TransitionEaseProp)
		.insert(AnimationDurationProp)
		.insert(TransformProp)
}
