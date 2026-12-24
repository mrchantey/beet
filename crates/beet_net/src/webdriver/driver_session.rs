use super::*;
use beet_core::exports::futures_lite::future;
use beet_core::prelude::*;

/// A session and the driver process started for it. Dropped, it closes the
/// browser, then kills the driver: a driver killed alone leaves Firefox running
/// and holding its profile.
pub(super) struct DriverSession {
	session: Session,
	/// `None` once killed.
	process: Option<ClientProcess>,
}

impl DriverSession {
	/// How long a drop waits for the browser to close.
	const CLOSE_DEADLINE: Duration = Duration::from_secs(5);

	/// Start a driver for `client` and open a session on it.
	pub async fn launch(
		client: Client,
		opts: NewSessionOptions,
	) -> Result<Self> {
		let process = ClientProcess::new_with_opts(client)?;
		let session = process.client().new_session_with_opts(opts).await?;
		Self {
			session,
			process: Some(process),
		}
		.xok()
	}

	/// The session.
	pub fn session(&self) -> &Session { &self.session }

	/// Close the browser, then kill the driver.
	pub async fn kill(mut self) -> Result { self.close().await }

	async fn close(&mut self) -> Result {
		let Some(process) = self.process.take() else {
			return Ok(());
		};
		let closed = self.session.clone().kill().await;
		process.kill()?;
		closed
	}
}

impl Drop for DriverSession {
	fn drop(&mut self) {
		if self.process.is_none() {
			return;
		}
		let closed = async_ext::block_on(future::or(self.close(), async {
			time_ext::sleep(Self::CLOSE_DEADLINE).await;
			bevybail!("not closed within {:?}", Self::CLOSE_DEADLINE)
		}));
		if let Err(err) = closed {
			warn!("closing a WebDriver browser: {err}");
		}
	}
}
