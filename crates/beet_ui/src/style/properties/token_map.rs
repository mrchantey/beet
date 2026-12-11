//! Every property's css, each domain registering its own.
use super::*;
use crate::style::*;

/// The css of every style property.
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.with_extend(color::token_map())
		.with_extend(diagram::token_map())
		.with_extend(geometry::token_map())
		.with_extend(layout::token_map())
		.with_extend(motion::token_map())
		.with_extend(position::token_map())
		.with_extend(svg::looks_token_map())
		.with_extend(text::token_map())
		.with_extend(typography::token_map())
		.with_extend(visual::token_map())
}
