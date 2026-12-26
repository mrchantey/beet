//! A web page being worked, whoever drives it.
//!
//! [`Page`] and [`WebElement`] are the handles every caller holds, a test, a
//! script or an adapter for a site with no open api, written once over a
//! [`PageProvider`]. A [`Browser`] is the same over a [`BrowserProvider`], its
//! tabs its child entities, each a [`Tab`] with its [`Page`].
//!
//! ```no_run
//! # use beet_core::prelude::*;
//! # use beet_net::prelude::*;
//! # async fn demo(page: Page) -> Result {
//! page.navigate("https://example.com").await?;
//! page.click_text("More information...").await?;
//! let send = page.try_find(Locator::role("button").named("Send")).await?;
//! send.click().await?;
//! # Ok(())
//! # }
//! ```
//!
//! # Providers
//!
//! - WebDriver, `BidiPage` in [`webdriver`](crate::prelude::webdriver), native:
//!   a real browser driven from outside.
//! - `WindowPage`, wasm: the window this runtime runs in or a frame of it,
//!   driven from inside.
//! - `ExtensionPage`, `beet_browser`'s: a tab of the browser this runtime is an
//!   extension of.
//!
//! What one may lack is a [`PageAbility`], asked with [`Page::supports`]. A
//! caller names no provider, so what it does without one is its own to say,
//! and a provider asked for what it lacks answers
//! [`BrowserError::Unsupported`]. Every provider passes one suite, `page_test`.
//!
//! # Functions
//!
//! What a page is asked to run is a [`PageFunction`], declared beside its
//! caller, so a provider may hold every function it will ever call. Text sent
//! to run is [`Page::evaluate`], which no browser lets an extension do, so an
//! ability of its own, [`PageAbility::Evaluate`]: a test's to use, never an
//! adapter's.
//!
//! # Realms
//!
//! A page's own scripts may redefine any global they can reach, the DOM's
//! prototypes included. [`Realm::Beet`] is a world the page can neither see
//! nor alter, over the same document. The handles read through it wherever
//! the provider has one, while [`Page::evaluate`] runs in [`Realm::Page`], as
//! the page's own scripts do.

mod browser;
mod browser_error;
mod browser_provider;
mod cookies;
mod element;
mod export_pdf;
#[cfg(target_arch = "wasm32")]
mod frame_browser;
mod input;
mod locator;
#[cfg(any(test, feature = "testing"))]
mod matchers;
mod page;
mod page_function;
mod page_outline;
mod page_provider;
#[cfg(any(test, feature = "testing"))]
pub mod page_test;
mod screenshot;
mod watched_nodes;
#[cfg(target_arch = "wasm32")]
mod window_page;

pub use browser::*;
pub use browser_error::*;
pub use browser_provider::*;
pub use cookies::*;
pub use element::*;
pub use export_pdf::*;
#[cfg(target_arch = "wasm32")]
pub use frame_browser::*;
pub use input::*;
pub use locator::*;
pub use page::*;
pub use page_function::*;
pub use page_outline::*;
pub use page_provider::*;
pub use screenshot::*;
pub use watched_nodes::*;
#[cfg(target_arch = "wasm32")]
pub use window_page::*;
