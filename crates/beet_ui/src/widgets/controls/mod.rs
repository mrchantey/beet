//! The hand-authored controls a form is built from: [`Button`], [`Checkbox`],
//! the text/number/select fields, the [`Slider`] alone or beside its typed
//! number as a [`SliderField`], the [`ColorField`], their [`Form`], the
//! [`Error`] pair, [`Table`], a params-bound record's [`RecordChanges`], the
//! [`RecordName`] a list's next verb takes, and the [`NarrowList`] a reader
//! narrows.
//!
//! These take authored props, not a schema, the generated counterparts living in
//! [`schema_ui`](super::schema_ui), which dispatches to these same controls.
//! When a bound control's edit reaches its document is its
//! [`WritePolicy`](beet_core::prelude::WritePolicy), enforced by
//! [`write_policy`].
pub(in crate::widgets) mod button;
mod checkbox;
pub(in crate::widgets) mod color_field;
pub(in crate::widgets) mod error;
mod form;
mod narrow_list;
mod record_changes;
mod record_name;
mod slider;
mod slider_field;
mod table;
pub(in crate::widgets) mod write_policy;

pub use button::*;
pub use checkbox::*;
pub use color_field::*;
pub use error::*;
pub use form::*;
pub use narrow_list::*;
pub use record_changes::*;
pub use record_name::*;
pub use slider::*;
pub use slider_field::*;
pub use table::*;
