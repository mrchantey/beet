//! The payload a scheduled invoke delivers, the one shape both a deploy
//! declaration and a serverless adapter read, and the table of them a cron
//! trigger, which delivers only its expression, is looked up in.

use crate::prelude::*;
use beet_core::prelude::*;

/// The request a timer dispatches, rendered into the schedule at deploy time and
/// deserialized by the adapter the invoke arrives at.
///
/// A serverless function has no listener, so a schedule cannot send it an http
/// request: it delivers a json payload verbatim. This is that payload. Owning it
/// as one type is what keeps the two sides from drifting — the deploy never
/// hand-crafts a fake http event, and the adapter never guesses which of a
/// provider's event shapes it was handed.
///
/// The [`kind`](Self::kind) tag is load-bearing: a schedule renders its payload
/// at deploy time and keeps invoking with it until the next deploy, so a stale
/// schedule reaching a newer binary is ordinary rather than exceptional. An
/// unrecognized payload fails to deserialize and the invoke fails loudly, rather
/// than dispatching some default request.
#[derive(Debug, Clone, PartialEq, Get, SetWith, Serialize, Deserialize)]
pub struct ScheduledInvoke {
	/// The wire tag, so a payload that is not a beet invoke never dispatches.
	#[set_with(skip)]
	kind: ScheduledInvokeKind,
	/// The method the dispatched request carries.
	method: HttpMethod,
	/// The route this invoke dispatches, optionally carrying query params, ie
	/// `analytics/rollup?full=true`.
	#[set_with(into)]
	path: SmolStr,
}

impl ScheduledInvoke {
	/// A `POST` invoke of `path`, the shape a job takes: a scheduled dispatch
	/// acts, it does not fetch.
	pub fn new(path: impl Into<SmolStr>) -> Self {
		Self {
			kind: ScheduledInvokeKind::V1,
			method: HttpMethod::Post,
			path: path.into(),
		}
	}

	/// The request this invoke dispatches, the counterpart of the http request a
	/// listener would have parsed.
	pub fn into_request(self) -> Request {
		Request::new(self.method, self.path.as_str())
	}

	/// Dispatch this invoke through `dispatch`, answering the response body as
	/// text, so a run's report lands in the logs. A response failing by the
	/// status ladder a one-shot command exits by fails the invoke, naming its
	/// path, status and body, so the platform marks the invocation failed.
	pub async fn dispatch<Fut>(
		self,
		dispatch: impl FnOnce(Request) -> Fut,
	) -> Result<String>
	where
		Fut: Future<Output = Response>,
	{
		let path = self.path.clone();
		info!("⏱ scheduled invoke: {} {path}", self.method);
		let (parts, body) = dispatch(self.into_request()).await.into_parts();
		let text =
			String::from_utf8_lossy(&body.into_bytes().await?).into_owned();
		if parts.status_to_exit_code().is_err() {
			bevybail!(
				"the scheduled invoke of `{path}` failed with {}: {text}",
				parts.status()
			);
		}
		text.xok()
	}

	/// The invoke a delivered payload names, or a loud error naming what
	/// arrived: an adapter that guessed here would dispatch some default route
	/// on every event the function is ever sent.
	#[cfg(feature = "json")]
	pub fn from_payload(payload: &[u8]) -> Result<Self> {
		json_ext::from_slice(payload).map_err(|err| {
			bevyhow!(
				"a scheduled invoke delivered a payload this binary cannot dispatch: {err}\npayload: {}",
				String::from_utf8_lossy(payload)
			)
		})
	}
}

/// The [`ScheduledInvoke`] wire tag, whose serialized name is both the
/// discriminator and the version: a payload the adapter does not recognize is a
/// deserialize failure, never a silently different request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScheduledInvokeKind {
	/// The current shape: a method and a route.
	#[serde(rename = "beet.scheduled_invoke.v1")]
	V1,
}

/// The invokes a runtime's cron triggers dispatch, by expression.
///
/// A platform cron trigger, ie a Cloudflare Worker's `triggers.crons`, carries
/// no payload: the handler is told only which expression fired. So the deploy
/// renders this table beside the triggers, from the same `ScheduledJobBlock`s,
/// into the runtime's environment as [`VAR`](Self::VAR), and the handler
/// dispatches every invoke its expression names. It is the counterpart of the
/// payload an EventBridge schedule delivers verbatim, never a launch knob.
#[derive(Debug, Clone, Default, PartialEq, Deref, Serialize, Deserialize)]
pub struct CronInvokes(BTreeMap<SmolStr, Vec<ScheduledInvoke>>);

impl CronInvokes {
	/// The environment variable a deploy renders the table into.
	pub const VAR: &'static str = "BEET_CRON_INVOKES";

	/// Add `invoke` to the ones `cron` fires.
	pub fn insert(
		&mut self,
		cron: impl Into<SmolStr>,
		invoke: ScheduledInvoke,
	) {
		self.0.entry(cron.into()).or_default().push(invoke);
	}

	/// The invokes `cron` fires, refused naming the declared expressions when
	/// it fires none: a trigger the table lacks is a deploy that drifted, and
	/// answering it with nothing would hide a job that never runs.
	pub fn fired_by(&self, cron: &str) -> Result<&[ScheduledInvoke]> {
		self.0.get(cron).map(Vec::as_slice).ok_or_else(|| {
			bevyhow!(
				"the cron trigger `{cron}` fired, but `{}` names only {:?}",
				Self::VAR,
				self.0.keys().collect::<Vec<_>>()
			)
		})
	}

	/// The table this process was deployed with, empty when it was given
	/// none.
	#[cfg(feature = "json")]
	pub fn from_env() -> Result<Self> {
		match env_ext::var(Self::VAR) {
			Ok(text) => json_ext::from_str(&text),
			Err(_) => Self::default().xok(),
		}
	}

	/// The table as its environment variable's value.
	#[cfg(feature = "json")]
	pub fn to_var(&self) -> Result<String> { json_ext::to_string(self) }
}

// the round trip is the payload's whole job, and both halves of it need json
#[cfg(all(test, feature = "json"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// The round trip the two sides depend on: what a deploy renders is what an
	/// adapter dispatches, query params included.
	#[beet_core::test]
	fn round_trips_into_a_request() {
		let json = json_ext::to_string(&ScheduledInvoke::new(
			"analytics/rollup?full=true",
		))
		.unwrap();
		json.as_str().xpect_contains("beet.scheduled_invoke.v1");
		let request = ScheduledInvoke::from_payload(json.as_bytes())
			.unwrap()
			.into_request();
		request.method().xpect_eq(HttpMethod::Post);
		request.path().xpect_eq(&["analytics", "rollup"]);
		request.get_param("full").unwrap().xpect_eq("true");
	}

	/// A failing route fails the invoke, naming its path and status.
	#[beet_core::test]
	async fn a_failing_route_fails_the_invoke() {
		ScheduledInvoke::new("jobs/ok")
			.dispatch(async |_| Response::ok_text("done"))
			.await
			.unwrap()
			.xpect_eq("done");
		ScheduledInvoke::new("jobs/missing")
			.dispatch(async |_| Response::from_status(StatusCode::NOT_FOUND))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`jobs/missing` failed with 404");
	}

	/// The table round trips through its variable, and an expression it lacks
	/// is refused naming the ones it has.
	#[beet_core::test]
	fn cron_invokes_round_trip() {
		let mut invokes = CronInvokes::default();
		invokes.insert("0 3 * * *", ScheduledInvoke::new("rollup"));
		let read: CronInvokes =
			json_ext::from_str(&invokes.to_var().unwrap()).unwrap();
		read.fired_by("0 3 * * *")
			.unwrap()
			.xpect_eq(&[ScheduledInvoke::new("rollup")][..]);
		read.fired_by("0 4 * * *")
			.unwrap_err()
			.to_string()
			.xpect_contains("`0 4 * * *` fired")
			.xpect_contains("0 3 * * *");
	}

	/// A payload from some other event source never dispatches: the tag is
	/// required, so an unrecognized shape fails here rather than at the route it
	/// guessed.
	#[beet_core::test]
	fn an_untagged_payload_is_rejected() {
		ScheduledInvoke::from_payload(
			br#"{"method":"Post","path":"analytics/rollup"}"#,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("cannot dispatch")
		.xpect_contains("kind");
	}
}
