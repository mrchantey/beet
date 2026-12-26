//! A browser driven from outside through WebDriver BiDi, Chrome and Firefox
//! alike: the native provider of a [`Page`](crate::prelude::Page) and a
//! [`Browser`](crate::prelude::Browser).
//!
//! A test or a script starts a [`DrivenPage`], or a [`PageHarness`] serving a
//! layout beside one. A scene declares a [`WebDriverBrowser`].
//!
//! # Features
//!
//! - [`BidiPage`] and [`BidiBrowser`], the providers, with every
//!   [`PageAbility`](crate::prelude::PageAbility)
//! - [`Session`] management with typed event subscriptions
//! - Console, network and response [`Collector`]s, with a network-quiet drain
//! - A persistent profile, so a login outlives the session

mod bidi_browser;
mod bidi_page;
mod bidi_value;
mod browser_profile;
mod client;
mod collector;
mod driven_page;
mod driver_session;
// the serve-a-bundle harness runs a real listener, so it needs the server half
// beside the webdriver half
#[cfg(all(any(test, feature = "testing"), feature = "server"))]
mod harness;
mod session;
#[cfg(test)]
mod test_fixtures;
mod webdriver_browser;

pub use bidi_browser::*;
pub use bidi_page::*;
pub use browser_profile::*;
pub use client::*;
pub use collector::*;
pub use driven_page::*;
pub use driver_session::*;
#[cfg(all(any(test, feature = "testing"), feature = "server"))]
pub use harness::*;
pub use session::*;
pub use webdriver_browser::*;
