//! [`MemoryMail`]: mail that goes nowhere.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// Keeps every message in this process and sends none, for a test or for
/// trying a runtime: each is logged, its text included, so a person at the
/// terminal reads the code they were sent.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = MailSender::on_insert::<Self>)]
pub struct MemoryMail {
	#[reflect(ignore)]
	sent: Arc<RwLock<Vec<Mail>>>,
}

impl MemoryMail {
	/// Every message sent, the oldest first.
	pub fn sent(&self) -> Vec<Mail> {
		self.sent
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.clone()
	}
}

impl MailProvider for MemoryMail {
	fn describe(&self) -> String { "memory, which sends nothing".into() }

	fn send(&self, mail: Mail) -> SendBoxedFuture<Result> {
		info!("to {}: {}\n{}", mail.to, mail.subject, mail.text);
		self.sent
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.push(mail);
		Box::pin(async { OK })
	}
}
