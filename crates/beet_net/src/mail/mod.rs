//! Mail a runtime sends a person: a code, a receipt, a notice of what
//! happened to their account.
//!
//! [`MailSender`] is the erased handle over whoever carries it, landed on the
//! entity declaring one: `<SesMail/>` through Amazon SES on every target,
//! `<SmtpMail/>` through any provider's own server natively, and
//! `<MemoryMail/>` keeping it for a test to read.
mod mail_sender;
mod memory_mail;
#[cfg(feature = "aws")]
mod ses_mail;
#[cfg(all(
	feature = "byte_stream",
	feature = "rustls-tls",
	not(target_arch = "wasm32")
))]
mod smtp_mail;
use beet_core::prelude::*;
pub use mail_sender::*;
pub use memory_mail::*;
#[cfg(feature = "aws")]
pub use ses_mail::*;
#[cfg(all(
	feature = "byte_stream",
	feature = "rustls-tls",
	not(target_arch = "wasm32")
))]
pub use smtp_mail::*;

/// Registers every [`MailProvider`] this build has, each a tag.
#[derive(Default)]
pub(crate) struct MailPlugin;

impl Plugin for MailPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<MemoryMail>();
		#[cfg(feature = "aws")]
		app.register_type::<SesMail>();
		#[cfg(all(
			feature = "byte_stream",
			feature = "rustls-tls",
			not(target_arch = "wasm32")
		))]
		app.register_type::<SmtpMail>();
	}
}
