//! Views: an element showing something that lives outside its page and may
//! outlast it, its *subject*, ie a program on a pseudoterminal or a window of
//! another process.
//!
//! ```mermaid
//! flowchart TD
//!     subject["Subject, by its key<br/>SubjectOwner, CellGrid or PixelFrame"]
//!     view["View, naming that key"]
//!     view -->|SubjectRef, while both are here| subject
//!     subject -->|cells or a frame| paint[painted in the view's box, on any surface]
//!     view -->|LeaseHolderOf, one view at a time| holds[the lease]
//!     holds -->|its box, or the only view's, OfferedSize| subject
//!     holds -->|its keys, pointer and pastes, SubjectInput| subject
//! ```
//!
//! # The subject
//!
//! A subject is an entity that is a child of no page, so despawning a page
//! leaves it running, and a view despawned never ends one. It carries:
//!
//! - [`Subject`], its key, which its runtime never gives another subject.
//! - [`SubjectOwner`], who may type into it, resize it and end it.
//! - [`CellGrid`] or [`PixelFrame`], what its views show, written by whatever
//!   runs it.
//! - [`OfferedSize`], written by the view sizing it ([`SizingViews`]): the
//!   size its box has room for, in cells or in pixels. A subject takes the
//!   offer by writing content of that size, in its own time or never.
//! - [`OfferedScale`], written beside it: how large a css pixel is there, for
//!   a subject drawing at a scale of its own.
//!
//! It hears its input as [`SubjectInput`] and its owner ending it as
//! [`EndSubject`], entity events on itself. A copy of a subject running
//! elsewhere carries the same components and answers the same events, so a
//! view cannot tell one from the other.
//!
//! # The view
//!
//! Each kind of subject has a tag of its own, a component requiring [`View`],
//! which names the subject by its key:
//!
//! ```
//! # use beet_core::prelude::*;
//! # use beet_ui::prelude::*;
//! /// A view of a clock.
//! #[derive(Default, Component, Reflect)]
//! #[reflect(Component, Default)]
//! #[require(View)]
//! struct ClockView;
//!
//! let mut world = ViewPlugin::world();
//! let key = Rkey::parse("clock").unwrap();
//! let view = world.spawn((ClockView, View::new(key.clone()))).id();
//! // no clock is running yet
//! world.get::<SubjectRef>(view).xpect_none();
//! let clock = world.spawn(Subject::new(key)).id();
//! world.get::<SubjectRef>(view).unwrap().subject().xpect_eq(clock);
//! ```
//!
//! While its subject is here a view is a replaced box, painted from the
//! subject's content and its children never laid out. While it is gone the
//! view's children are shown in its place, ie what offers to start another.
//! It carries [`View::ANY`], beside [`View::NO_SUBJECT`] while its subject is gone
//! and [`View::HOLDS_LEASE`] while it holds the lease, element states a rule
//! selects:
//!
//! ```
//! # use beet_core::prelude::*;
//! # use beet_ui::prelude::*;
//! # use beet_ui::style::*;
//! Rule::new()
//! 	.with_selector(Selector::state(View::NO_SUBJECT))
//! 	.with_value(style::properties::BackgroundColor, Color::BLACK);
//! ```
//!
//! Focus stays on a view losing its subject, so what is still typed at a
//! program as it ends reaches no other, whatever `Enter` is in it.
//!
//! # The lease
//!
//! One view of a subject at a time holds its lease ([`LeaseHolderOf`]), and
//! only while its owner is at that view's surface ([`SurfaceCaller`]): a
//! surface closed, given another caller or shown another page frees it.
//! [`LeaseQuery`] is the one way it is taken and given up and its subject
//! ended, checking who asks, so the [`TakeLease`], [`GiveUpLease`] and
//! [`EndShownSubject`] actions, a press on a view and a route each refuse the
//! same callers. Taking it moves it from the view that held it. Every other
//! view watches: it shows what the subject gives, clipped to its box or
//! scrolled in it, and sends nothing.
//!
//! The view holding it sizes the subject. While none does the only view there
//! is sizes it all the same, and of several none, until one is typed into.
//!
//! Watching asks nobody: a view shows whatever subject its key names, but for
//! a [`PrivateSubject`], which it shows only while the subject's owner is at
//! its surface.
//!
//! # What is a view's own
//!
//! A kind of view may keep a place or a selection no other view of its
//! subject shows:
//!
//! - A [`CellGrid`] on the view itself is painted in place of its subject's,
//!   ie an earlier part of a program's output.
//! - [`ViewScrollRoom`] says how far it may scroll either way.
//! - `ViewPointer` is the pointer over a view that does not take it for its
//!   subject, ie to select in one that watches. The page hears it too, but
//!   for a wheel with room left its way.
//! - [`ViewDrag`] marks a drag the view acted on, whose release then takes no
//!   lease.
//!
//! # Input
//!
//! A focused view holding the lease takes every key, paste and pointer edge
//! for its subject before the page hears it, `Tab` and `Ctrl+C` included.
//! The exception is an intent the document keeps for itself: a claim declared
//! on the view element, ie [`LeaveView`], bound to `Ctrl+]` as a rule any
//! document rebinds, or on an ancestor that [`KeepsClaims`].
//!
//! ```
//! # use beet_core::prelude::*;
//! # use beet_ui::prelude::*;
//! # use beet_ui::style::*;
//! // Ctrl+Tab steps to the next view rather than reaching the subject
//! Rule::new()
//! 	.with_selector(Selector::state(View::ANY))
//! 	.with_value(
//! 		FocusNext,
//! 		ControlBinding::new("Tab").with_held(vec!["Control".into()]),
//! 	);
//! ```
mod cell_grid;
pub use cell_grid::*;
#[cfg(feature = "views")]
mod lease;
#[cfg(feature = "views")]
pub use lease::*;
mod pixel_frame;
pub use pixel_frame::*;
mod subject;
pub use subject::*;
#[cfg(all(
	feature = "views",
	feature = "scene",
	feature = "surface_input",
	feature = "testing"
))]
mod surface_bench;
#[cfg(all(
	feature = "views",
	feature = "scene",
	feature = "surface_input",
	feature = "testing"
))]
pub use surface_bench::*;
#[cfg(all(feature = "views", feature = "keyboard"))]
mod subject_input;
#[cfg(all(feature = "views", feature = "keyboard"))]
pub use subject_input::*;
#[cfg(all(feature = "views", any(test, feature = "testing")))]
mod test_subject;
#[cfg(all(feature = "views", any(test, feature = "testing")))]
pub use test_subject::*;
#[allow(clippy::module_inception)]
mod view;
pub use view::*;
mod view_content;
pub(crate) use view_content::*;
#[cfg(all(feature = "views", feature = "keyboard"))]
mod view_input;
#[cfg(all(feature = "views", feature = "keyboard"))]
pub use view_input::*;
#[cfg(feature = "views")]
mod view_plugin;
#[cfg(feature = "views")]
pub use view_plugin::*;
#[cfg(all(
	test,
	feature = "tui",
	feature = "pixel",
	feature = "scene",
	feature = "testing"
))]
mod test;
#[cfg(all(
	test,
	feature = "tui",
	feature = "pixel",
	feature = "scene",
	feature = "testing"
))]
mod test_desk;
#[cfg(all(
	test,
	feature = "tui",
	feature = "pixel",
	feature = "scene",
	feature = "testing"
))]
pub(crate) use test_desk::Desk;
#[cfg(all(
	test,
	feature = "tui",
	feature = "pixel",
	feature = "scene",
	feature = "testing"
))]
pub(crate) mod two_surfaces;
#[cfg(feature = "views")]
mod view_subject;
#[cfg(all(
	feature = "views",
	feature = "style",
	feature = "surface_input",
	target_arch = "wasm32"
))]
pub(crate) use view_subject::SizeOffers;
