use beet_core::prelude::*;
use beet_net::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// A reply made through a page, written down before the press that sends it.
///
/// A browser may stop an extension between the press and the site's answer, and
/// then only this row says that a reply may have gone. It is
/// [recovered](SiteReplies::recover) on the next start by looking for it, never
/// by pressing again: only its user sends it twice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TypePath)]
pub struct SiteReply {
	/// Its key, minted as it is written down.
	pub id: Tid,
	/// Where it was sent, as its adapter names a thread.
	pub thread: SmolStr,
	/// What it says.
	pub text: String,
	/// How many replies saying this the thread held before it, since people
	/// say the same thing twice.
	pub earlier: u32,
	/// Whether it went.
	pub state: ReplyState,
}

/// Whether a [`SiteReply`] went.
#[derive(
	Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TypePath,
)]
pub enum ReplyState {
	/// Pressed, or about to be: whether it went is not yet known.
	Pressed,
	/// Seen in its thread.
	Sent,
	/// Pressed and never seen, so its user looks.
	Unknown,
}

impl TableStoreRow for SiteReply {
	fn key(&self) -> TableKey { self.id.into() }
}

/// The replies a site's own tables hold ([`SharedSites::with_tables`]).
#[derive(Debug, Clone, SetWith)]
pub struct SiteReplies {
	/// Where they are kept.
	#[set_with(skip)]
	tables: TableStore,
	/// How long a reply is looked for.
	timeout: Duration,
}

impl SiteReplies {
	/// The replies `tables` hold.
	pub fn new(tables: TableStore) -> Self {
		Self {
			tables,
			timeout: Duration::from_secs(10),
		}
	}

	/// Every one, oldest first.
	pub async fn all(&self) -> Result<Vec<SiteReply>> {
		let mut replies = self.tables.table::<SiteReply>().get_all().await?;
		replies.sort_by_key(|reply| reply.id);
		replies.xok()
	}

	/// Write down a reply of `text` to `thread`, `press` what sends it, then
	/// look for it with `count`, how many replies saying `text` the thread shows
	/// now. Answers what is kept.
	///
	/// `press` presses once whatever comes of it, as [`WebElement::click`] does:
	/// one that failed may still have sent the reply, so it is looked for and
	/// never pressed again.
	///
	/// All an adapter does before the press, ie typing it, comes before this, so
	/// a page that has changed fails with nothing sent and nothing kept.
	pub async fn press<Press, Count>(
		&self,
		thread: impl Into<SmolStr>,
		text: impl Into<String>,
		press: Press,
		count: impl Fn() -> Count,
	) -> Result<SiteReply>
	where
		Press: Future<Output = Result>,
		Count: Future<Output = Result<u32>>,
	{
		let mut reply = SiteReply {
			id: Tid::now(),
			thread: thread.into(),
			text: text.into(),
			earlier: count().await?,
			state: ReplyState::Pressed,
		};
		let table = self.tables.table::<SiteReply>();
		table.push(reply.clone()).await?;
		// a press that failed may still have been one
		if let Err(err) = press.await {
			warn!("a reply to {} may not have been sent: {err}", reply.thread);
		}
		reply.state = self.look(&reply, count).await;
		table.put(reply.clone()).await?;
		reply.xok()
	}

	/// Look, with `count` as in [`press`](Self::press), for each reply cut short
	/// before what came of it was kept. What another looking meanwhile has seen of
	/// one stands, ie a second page of the same thread showing it later.
	pub async fn recover<Count>(
		&self,
		count: impl Fn(SiteReply) -> Count,
	) -> Result
	where
		Count: Future<Output = Result<u32>>,
	{
		for mut reply in self.all().await? {
			if reply.state == ReplyState::Pressed {
				reply.state = self.look(&reply, || count(reply.clone())).await;
				let table = self.tables.table::<SiteReply>();
				let kept = table.get(reply.key()).await?;
				if reply.state == ReplyState::Sent
					|| kept
						.is_some_and(|kept| kept.state == ReplyState::Pressed)
				{
					table.put(reply).await?;
				}
			}
		}
		Ok(())
	}

	/// Whether the thread shows `reply`, asked until it does or the timeout. A
	/// page between two documents answers nothing for a while.
	async fn look<Count>(
		&self,
		reply: &SiteReply,
		count: impl Fn() -> Count,
	) -> ReplyState
	where
		Count: Future<Output = Result<u32>>,
	{
		let start = Instant::now();
		loop {
			let seen = count().await;
			if seen.as_ref().is_ok_and(|seen| *seen > reply.earlier) {
				return ReplyState::Sent;
			}
			if start.elapsed() >= self.timeout {
				if let Err(err) = seen {
					warn!("{} could not be looked at: {err}", reply.thread);
				}
				return ReplyState::Unknown;
			}
			time_ext::sleep(poll_ext::DEFAULT_INTERVAL).await;
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn replies() -> SiteReplies {
		SiteReplies::new(TableStore::new(InMemoryTableStore::new()))
			.with_timeout(Duration::ZERO)
	}

	/// It is written down as pressed before it is pressed, and is what was seen
	/// after.
	#[beet_core::test]
	async fn is_kept_before_it_is_pressed() {
		let replies = replies();
		let thread = Store::new(1);
		let press = {
			let replies = replies.clone();
			async move {
				replies.all().await?[0].state.xpect_eq(ReplyState::Pressed);
				thread.set(2);
				Ok(())
			}
		};
		replies
			.press(
				"/thread",
				"hello",
				press,
				|| async move { thread.get().xok() },
			)
			.await
			.unwrap()
			.state
			.xpect_eq(ReplyState::Sent);
		replies.all().await.unwrap()[0]
			.state
			.xpect_eq(ReplyState::Sent);
	}

	/// The same words said before are not this reply.
	#[beet_core::test]
	async fn is_not_an_earlier_one() {
		replies()
			.press("/thread", "hello", async { Ok(()) }, || async { Ok(1) })
			.await
			.unwrap()
			.state
			.xpect_eq(ReplyState::Unknown);
	}

	/// One cut short is looked for on the next start, and then no more.
	#[beet_core::test]
	async fn recovers_by_looking() {
		let replies = replies();
		for text in ["there", "not there"] {
			replies
				.tables
				.table::<SiteReply>()
				.push(SiteReply {
					id: Tid::now(),
					thread: "/thread".into(),
					text: text.into(),
					earlier: 0,
					state: ReplyState::Pressed,
				})
				.await
				.unwrap();
		}
		let looks = Store::new(0);
		for _ in 0..2 {
			replies
				.recover(|reply| async move {
					looks.set(looks.get() + 1);
					match reply.text.as_str() {
						"there" => Ok(1),
						_ => Ok(0),
					}
				})
				.await
				.unwrap();
		}
		replies
			.all()
			.await
			.unwrap()
			.into_iter()
			.map(|reply| reply.state)
			.collect::<Vec<_>>()
			.xpect_eq(vec![ReplyState::Sent, ReplyState::Unknown]);
		looks.get().xpect_eq(2);
	}
}
