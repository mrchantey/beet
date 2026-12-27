//! Typed event collectors over the session's BiDi event stream.
//!
//! A collector pairs a [`Session::events`] receiver with a parse function,
//! accumulating typed events for later assertion ([`Collector::drain`]) or
//! live streaming ([`Collector::recv`]). Construct via [`BidiPage::console`] and
//! [`BidiPage::network`], which also issue the `session.subscribe`.

use super::BidiPage;
use crate::prelude::*;
use beet_core::exports::async_channel;
use beet_core::prelude::*;

/// A typed accumulator over one BiDi event subscription.
pub struct Collector<T> {
	rx: async_channel::Receiver<Value>,
	parse: fn(&Value) -> Option<T>,
}

impl<T> Collector<T> {
	pub(crate) fn new(
		rx: async_channel::Receiver<Value>,
		parse: fn(&Value) -> Option<T>,
	) -> Self {
		Self { rx, parse }
	}

	/// All events received so far, non-blocking.
	pub fn drain(&self) -> Vec<T> {
		let mut items = Vec::new();
		while let Ok(event) = self.rx.try_recv() {
			if let Some(item) = (self.parse)(&event) {
				items.push(item);
			}
		}
		items
	}

	/// Drain until no event has arrived for `quiet_for`, bounded by
	/// `deadline` from the call: the network-idle wait, for a page that keeps
	/// fetching after `load` (a single-page app filling itself in). Everything
	/// received in the window is returned, in order.
	pub async fn drain_until_quiet(
		&self,
		quiet_for: Duration,
		deadline: Duration,
	) -> Vec<T> {
		let start = Instant::now();
		let mut quiet = Debounce::new(quiet_for);
		quiet.touch(start);
		let mut items = Vec::new();
		loop {
			time_ext::sleep(poll_ext::DEFAULT_INTERVAL).await;
			let now = Instant::now();
			let batch = self.drain();
			if !batch.is_empty() {
				quiet.touch(now);
				items.extend(batch);
			}
			if quiet.is_settled(now) || now.duration_since(start) >= deadline {
				return items;
			}
		}
	}

	/// Await the next event, skipping frames the parser rejects.
	pub async fn recv(&self) -> Result<T> {
		loop {
			let event = self
				.rx
				.recv()
				.await
				.map_err(|_| bevyhow!("event stream closed"))?;
			if let Some(item) = (self.parse)(&event) {
				return Ok(item);
			}
		}
	}
}

/// One console line (or uncaught error) from `log.entryAdded`.
#[derive(Debug, Clone)]
pub struct ConsoleEntry {
	/// The severity, mapped onto [`log::Level`] (bidi has no `trace`).
	pub level: log::Level,
	/// The rendered message text.
	pub text: String,
}

impl ConsoleEntry {
	/// Whether this entry is an error, including uncaught exceptions.
	pub fn is_error(&self) -> bool { self.level == log::Level::Error }

	/// Whether this entry is a warning.
	pub fn is_warning(&self) -> bool { self.level == log::Level::Warn }

	fn parse(event: &Value) -> Option<Self> {
		let params = event.get("params")?;
		let level = match params.get("level")?.as_str().ok()? {
			"debug" => log::Level::Debug,
			"info" => log::Level::Info,
			"warn" => log::Level::Warn,
			"error" => log::Level::Error,
			_ => log::Level::Info,
		};
		Some(Self {
			level,
			text: params["text"].as_str().unwrap_or_default().to_string(),
		})
	}
}

/// One outgoing request from `network.beforeRequestSent`.
#[derive(Debug, Clone)]
pub struct RequestEvent {
	/// The request method.
	pub method: HttpMethod,
	/// The full request url.
	pub url: Url,
}

impl RequestEvent {
	fn parse(event: &Value) -> Option<Self> {
		let request = event.get("params")?.get("request")?;
		Some(Self {
			method: request.get("method")?.as_str().ok()?.parse().ok()?,
			url: Url::coerce(request.get("url")?.as_str().ok()?),
		})
	}
}

/// One completed response from `network.responseCompleted`.
#[derive(Debug, Clone)]
pub struct ResponseEvent {
	/// The method of the request this answers.
	pub method: HttpMethod,
	/// What the request was for as the browser says it, ie `image`, and empty
	/// where a script fetched it. `None` from a browser that does not say.
	pub destination: Option<SmolStr>,
	/// The http status code.
	pub status: StatusCode,
	/// The full request url.
	pub url: Url,
}

impl ResponseEvent {
	/// Whether this response failed (4xx/5xx). A failed subresource (eg a
	/// 403 favicon) raises no console error, so a client check needs both.
	///
	/// A script's read answered `404` is not a failure: absence is an answer
	/// to it, which is how a store reads a file that may be absent
	/// (`BlobStore::try_get`), and a script that needed the file reports that
	/// itself. The page's own, eg an image, has nothing else to report it.
	pub fn is_error(&self) -> bool {
		self.status.as_u16() >= 400
			&& !(self.status == StatusCode::NOT_FOUND && self.is_script_read())
	}

	/// Whether a script asked to read this, by `fetch` rather than an element
	/// or a navigation. Only a script sends a `HEAD`.
	fn is_script_read(&self) -> bool {
		match self.method {
			HttpMethod::Head => true,
			HttpMethod::Get => self.destination.as_deref() == Some(""),
			_ => false,
		}
	}

	fn parse(event: &Value) -> Option<Self> {
		let params = event.get("params")?;
		let request = params.get("request")?;
		let response = params.get("response")?;
		Some(Self {
			method: request.get("method")?.as_str().ok()?.parse().ok()?,
			destination: request
				.get("destination")
				.and_then(|destination| destination.as_str().ok())
				.map(SmolStr::from),
			status: StatusCode::new(
				response.get("status")?.as_u64().ok()? as u16
			),
			url: Url::coerce(response.get("url")?.as_str().ok()?),
		})
	}
}

impl BidiPage {
	/// Collect console output (and uncaught errors) for this page. The
	/// receiver is registered before the subscribe resolves, so nothing
	/// logged after the call can slip past.
	pub async fn console(&self) -> Result<Collector<ConsoleEntry>> {
		let rx = self.session().events("log.entryAdded");
		self.session()
			.subscribe(&["log.entryAdded"], Some(&[self.context()]))
			.await?;
		Collector::new(rx, ConsoleEntry::parse).xok()
	}

	/// Collect every request this page sends, from the moment of the call.
	pub async fn network(&self) -> Result<Collector<RequestEvent>> {
		let rx = self.session().events("network.beforeRequestSent");
		self.session()
			.subscribe(&["network.beforeRequestSent"], Some(&[self.context()]))
			.await?;
		Collector::new(rx, RequestEvent::parse).xok()
	}

	/// Collect every completed response, from the moment of the call.
	pub async fn responses(&self) -> Result<Collector<ResponseEvent>> {
		let rx = self.session().events("network.responseCompleted");
		self.session()
			.subscribe(&["network.responseCompleted"], Some(&[self.context()]))
			.await?;
		Collector::new(rx, ResponseEvent::parse).xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::webdriver::test_fixtures;

	/// The quiet drain returns what arrived, only once the stream has been
	/// quiet for the window, and never later than the deadline.
	#[beet_core::test]
	async fn drains_until_quiet() {
		use beet_core::exports::async_channel;
		let (tx, rx) = async_channel::unbounded::<Value>();
		let collector =
			Collector::new(rx, |event: &Value| event["n"].as_u64().ok());
		tx.send(value!({"n": 1})).await.unwrap();
		tx.send(value!({"n": 2})).await.unwrap();
		let start = Instant::now();
		collector
			.drain_until_quiet(
				Duration::from_millis(120),
				Duration::from_secs(5),
			)
			.await
			.xpect_eq(vec![1, 2]);
		(start.elapsed() >= Duration::from_millis(120)).xpect_true();
		// a stream that never quiets ends at the deadline, a hang the
		// runner's budget to catch
		let noisy = async {
			loop {
				tx.send(value!({"n": 3})).await.ok();
				time_ext::sleep(Duration::from_millis(20)).await;
			}
			// never reached: types the race's other arm
			#[allow(unreachable_code)]
			Vec::<u64>::new()
		};
		let drained = async {
			collector
				.drain_until_quiet(
					Duration::from_millis(200),
					Duration::from_millis(300),
				)
				.await
		};
		let items =
			beet_core::exports::futures_lite::future::or(drained, noisy).await;
		(items.len() > 0).xpect_true();
	}

	#[beet_core::test(timeout_ms = 30_000)]
	#[ignore = "smoketest"]
	async fn collects_console_and_network() {
		let url = test_fixtures::page_url(
			"collector",
			r#"<html><body>
			<button id="log">log</button>
			<script>
			document.querySelector('#log').addEventListener('click', () => {
				console.log('clicked!');
				console.error('oh no');
			});
			</script>
			</body></html>"#,
		);
		let page = test_fixtures::visit(&url).await;
		let console = page.console().await.unwrap();
		let network = page.network().await.unwrap();

		page.find("#log").await.click().await.unwrap();

		let mut entries = Vec::new();
		poll_ext::poll_result_async(async || {
			entries.extend(console.drain());
			(entries.len() >= 2)
				.then_some(())
				.ok_or_else(|| bevyhow!("only {} entries", entries.len()))
		})
		.await
		.unwrap();
		entries
			.iter()
			.any(|entry| entry.text.contains("clicked!") && !entry.is_error())
			.xpect_true();
		entries
			.iter()
			.any(|entry| entry.text.contains("oh no") && entry.is_error())
			.xpect_true();

		// a local click round-trip sends nothing over the network
		network.drain().xpect_empty();

		page.kill().await.unwrap();
	}

	/// A script's read of what is absent is answered, where the page's own,
	/// any write and any other failure are failures.
	#[beet_core::test]
	fn an_absent_read_is_not_a_failure() {
		let event = |method: &str, destination: Option<&str>, status: u64| {
			let request = match destination {
				Some(destination) => {
					value!({"method": method, "destination": destination})
				}
				None => value!({"method": method}),
			};
			ResponseEvent::parse(&value!({"params": {
				"request": request,
				"response": {"status": status, "url": "http://localhost/a"},
			}}))
			.unwrap()
			.is_error()
		};
		event("GET", Some(""), 404).xpect_false();
		event("HEAD", Some(""), 404).xpect_false();
		event("GET", Some(""), 500).xpect_true();
		event("HEAD", Some(""), 500).xpect_true();
		event("POST", Some(""), 404).xpect_true();
		event("GET", Some("image"), 404).xpect_true();
		event("GET", Some("image"), 200).xpect_false();
		// a browser that does not say what a read was for
		event("GET", None, 404).xpect_true();
		event("HEAD", None, 404).xpect_false();
	}
}
