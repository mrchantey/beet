//! [`PtySessionServer`], this world's PTY sessions told to one caller's
//! runtime.
use super::pty_attachment::*;
use super::session_connection::*;
use super::session_messages::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::sync::Arc;

/// Answers one caller about the PTY sessions of this world that are theirs,
/// over a [`PtySessionConnection`] from beyond the machine, ie a browser's tab.
///
/// It speaks as a [`PtyHolder`] does and believes nothing it is told of who
/// asks, the caller being whoever was proved as the connection opened:
///
/// - only their sessions are listed, watched and attached, another's being one
///   that never was,
/// - a program is started by [`PtySessionAsk::Start`] alone, which names none,
/// - what is typed is refused while another view holds the session's lease,
/// - every caller's sessions are ended by nobody here.
///
/// The sessions may be this world's own or replicas of a holder's, which know
/// no difference.
#[derive(Clone)]
pub struct PtySessionServer {
	caller: Caller,
	start: Arc<StartFn>,
}

/// Starts the program a caller may have, on a terminal of a size.
type StartFn = dyn 'static
	+ Send
	+ Sync
	+ Fn(PtySize) -> SendBoxedFuture<Result<PtySessionKey>>;

impl PtySessionServer {
	/// Answers `caller`, proved already, starting a session of theirs by
	/// `start`.
	pub fn new<Fut>(
		caller: Caller,
		start: impl 'static + Send + Sync + Fn(PtySize) -> Fut,
	) -> Self
	where
		Fut: 'static + Send + Future<Output = Result<PtySessionKey>>,
	{
		Self {
			caller,
			start: Arc::new(move |size| Box::pin(start(size))),
		}
	}

	/// Does the one thing asked over `lines`, until it is done or the other
	/// end is gone.
	///
	/// ## Errors
	/// Errors where what is asked is no [`PtySessionAsk`], and as the connection
	/// is cut.
	pub async fn answer(
		self,
		world: AsyncWorld,
		mut lines: PtySessionConnection,
	) -> Result {
		let Self { caller, start } = self;
		let greeted = caller.clone();
		let greeting = world
			.with(move |world: &mut World| {
				PtyAttachment::greeting(world, Some(&greeted))
			})
			.await;
		lines.write.send(&greeting).await?;
		match lines.read.next::<PtySessionAsk>().await? {
			None => OK,
			Some(PtySessionAsk::Watch) => {
				PtyAttachment::watch(world, lines, Some(caller)).await
			}
			Some(PtySessionAsk::Start { size }) => {
				let started: PtySessionAnswer<PtySessionKey> = start(size)
					.await
					.map_err(|err| err.to_string().trim().to_string());
				lines.write.send(&started).await
			}
			Some(PtySessionAsk::Attach {
				key,
				replica,
				cursor,
				with_log,
				..
			}) => {
				PtyAttachment::attach(
					world, lines, key, caller, replica, cursor, with_log,
				)
				.await
			}
			Some(PtySessionAsk::Write {
				key, replica, take, ..
			}) => {
				let session = PtyAttachment::owned(&world, key, caller).await?;
				PtyAttachment::write(
					&world, lines, session, replica, take, true,
				)
				.await
			}
			Some(PtySessionAsk::Open(_)) => {
				let refused: PtySessionAnswer<PtySessionKey> = Err(
					"a program is started by what declares it, never by name"
						.into(),
				);
				lines.write.send(&refused).await
			}
			Some(PtySessionAsk::EndAll) => {
				let refused: PtySessionAnswer<EndedAll> = Err(
					"every session is ended by whoever runs the runtime alone"
						.into(),
				);
				lines.write.send(&refused).await
			}
		}
	}
}
