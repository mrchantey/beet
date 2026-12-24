//! The wire protocol every out-of-process [`Script`] backend speaks.
//!
//! One request in, a stream of events out, and — for a world-bridged run — a
//! stream of replies back in. The embedded engine needs none of this (it calls
//! the engine directly), but a host-realm backend is reached across a boundary,
//! an iframe's `postMessage` (or, under the deno test harness, a Worker's), and
//! they all carry the same types. Keeping the protocol
//! transport-shaped is what makes those backends swappable: a persistent runner
//! or a pooled isolate is a change of transport, not a change of contract.
//!
//! The JavaScript half is the sandbox's worker ([`SandboxDocument::worker`]),
//! one file for every transport: its first message is the [`ScriptRequest`],
//! each after it a [`WorldReply`], and each it posts a [`ScriptEvent`]. The
//! source arrives already wrapped in an async function by `ScriptBody::wrap`, so
//! `await` is legal anywhere inside it, and is only ever data on its way in.
//!
//! The payload is JSON throughout, since every backend is a JavaScript host and
//! JSON is the one value language they all share natively.

use crate::prelude::*;
use beet_core::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// One evaluation request: the whole of what a backend needs to run a script.
///
/// There is deliberately little else here. The source, the bound input and the
/// resource ceilings are the bulk of what a script receives; the two flags are
/// the globals the host grants it. What the two flags do *not* carry is the
/// read/write reach: that is enforced at the `WorldBridge` on the host, per
/// call, and never crosses the wire — a backend is not a policy engine.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct ScriptRequest {
	/// The JavaScript source to evaluate.
	pub source: String,
	/// The value bound to the script's `input` global.
	pub input: Value,
	/// The ceilings the backend enforces, to whatever extent it can.
	pub limits: ScriptLimits,
	/// Whether to install the `world` global at all: false, and the script has
	/// no `world` to reach for.
	///
	/// Defaulted rather than required, so a request written by hand (or by an
	/// older bootstrap) still decodes as the worldless run it means.
	#[serde(default)]
	pub world: bool,
	/// Whether to install the `console` global. False deletes whatever the host
	/// realm ambiently provides, so a withheld console is absent rather than
	/// quietly writing to the host's own stdout.
	///
	/// Defaulted to true: a console is the ordinary grant, and a request written
	/// without one means the run it reads like.
	#[serde(default = "console_granted")]
	pub console: bool,
}

/// The `true` a missing [`ScriptRequest::console`] decodes as.
fn console_granted() -> bool { true }

/// One event from a running script: console output and world calls as they
/// happen, then exactly one terminal event ([`Output`](Self::Output) or
/// [`Error`](Self::Error)).
///
/// The non-terminal events stream rather than buffer, so a long-running
/// script's output reaches the host as it runs — a script that never returns
/// still shows what it did.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum ScriptEvent {
	/// A console line, tagged with the host stream it targets.
	Console {
		/// Which host stream the line targets.
		stream: ConsoleStream,
		/// The formatted line, without its trailing newline.
		line: String,
	},
	/// One `world` call, awaiting its [`WorldReply`].
	///
	/// Non-terminal, but unlike a console line it is a question: the script is
	/// blocked on the promise this call minted, and stays blocked until a reply
	/// carrying the same id travels back. Only a world-bridged request can
	/// produce these.
	World {
		/// What the script asked of the world, a [`WorldCall`] once
		/// [parsed](WorldCall::parse): left a [`Value`] here so a call whose
		/// arguments do not parse is still answered under its id.
		call: Value,
	},
	/// The script's completion value, the last event of a successful run.
	///
	/// `None` when the script returned nothing (a bare `console.log("hi")`),
	/// which decodes as `null` for the script's `Output`. The JS side simply
	/// omits the key, since `JSON.stringify` drops `undefined`.
	Output {
		/// The completion value, absent when the script produced none.
		#[serde(default)]
		value: Option<Value>,
	},
	/// The script (or the backend running it) failed, the last event of a failed
	/// run. A message rather than a typed error: the failure happened in another
	/// process or realm, so its type does not survive the crossing.
	Error {
		/// The flattened failure message.
		message: String,
	},
}

/// The JSON-lines codec: exactly one value per line, so a stream needs no
/// framing beyond the newline.
///
/// JSON string escaping guarantees the encoding is newline-free even when the
/// payload is not, which is what lets a line-oriented transport (a child
/// process's stdio) carry a multi-line script or a stack trace unaltered.
pub trait JsonLine: Sized + Serialize + DeserializeOwned {
	/// Encode as a single newline-free line, without the terminator.
	fn to_line(&self) -> Result<String> {
		json_ext::to_string(self)
			.map_err(|err| bevyhow!("script protocol: encode: {err}"))
	}

	/// Decode one line.
	fn from_line(line: &str) -> Result<Self> {
		json_ext::from_str(line)
			.map_err(|err| bevyhow!("script protocol: decode: {err}"))
	}
}

impl JsonLine for ScriptRequest {}
impl JsonLine for ScriptEvent {}

/// What one received protocol line means to a backend's read loop.
///
/// The transport-independent half of every backend's loop: a stdio reader and a
/// `postMessage` receiver differ in how they obtain a line, not in what a line
/// means.
pub(crate) enum Received {
	/// Nothing to answer: a console line, already forwarded to the sink, or
	/// traffic that is not ours at all.
	Continue,
	/// A world call, blocking the script until its reply travels back.
	Call(Value),
	/// The terminal event: the completion value, or the failure.
	Done(Result<Option<Value>>),
}

/// Classify one received protocol line, forwarding a console line to `sink` on
/// the way.
///
/// An unparseable line is [`Continue`](Received::Continue) rather than a
/// failure. The transport is never exclusively ours, a script can
/// `postMessage` itself, so unrecognized traffic is noise, not a protocol
/// violation.
pub(crate) fn apply_event<Sink>(line: &str, sink: &mut Sink) -> Received
where
	Sink: FnMut(ConsoleStream, &str),
{
	match ScriptEvent::from_line(line) {
		Ok(ScriptEvent::Console { stream, line }) => {
			sink(stream, &line);
			Received::Continue
		}
		Ok(ScriptEvent::World { call }) => Received::Call(call),
		Ok(ScriptEvent::Output { value }) => Received::Done(Ok(value)),
		Ok(ScriptEvent::Error { message }) => {
			Received::Done(Err(bevyhow!("{message}")))
		}
		Err(_) => Received::Continue,
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn request() -> ScriptRequest {
		ScriptRequest {
			source: "input.name".to_string(),
			input: value!({ "name": "ada" }),
			limits: ScriptLimits::default(),
			world: false,
			console: true,
		}
	}

	#[beet_core::test]
	fn request_round_trips() {
		ScriptRequest::from_line(&request().to_line().unwrap())
			.unwrap()
			.xpect_eq(request());
	}

	/// The whole point of the codec: a payload containing newlines still encodes
	/// to one line, so the reader can split on `\n` without a framing header.
	#[beet_core::test]
	fn multiline_payloads_stay_on_one_line() {
		let request = ScriptRequest {
			source: "const a = 1;\nconst b = 2;\nreturn a + b".to_string(),
			..request()
		};
		let line = request.to_line().unwrap();
		line.contains('\n').xpect_false();
		ScriptRequest::from_line(&line).unwrap().xpect_eq(request);
	}

	/// The two grants have opposite defaults, each the run its absence means: no
	/// world unless one is asked for, a console unless one is withheld.
	#[beet_core::test]
	fn missing_grants_decode_as_their_defaults() {
		let mut encoded = Value::from_serde(request()).unwrap();
		let fields = encoded.as_map_mut().unwrap();
		fields.remove("world");
		fields.remove("console");
		let request = encoded.into_serde::<ScriptRequest>().unwrap();
		request.world.xpect_false();
		request.console.xpect_true();
	}

	#[beet_core::test]
	fn events_round_trip() {
		let events = vec![
			ScriptEvent::Console {
				stream: ConsoleStream::Stdout,
				line: "hello".to_string(),
			},
			ScriptEvent::Console {
				stream: ConsoleStream::Stderr,
				line: "oops".to_string(),
			},
			ScriptEvent::World {
				call: value!({ "id": 2, "op": "despawn", "entity": "42v1" }),
			},
			ScriptEvent::Output {
				value: Some(value!(42)),
			},
			ScriptEvent::Output { value: None },
			ScriptEvent::Error {
				message: "boom".to_string(),
			},
		];
		for event in events {
			ScriptEvent::from_line(&event.to_line().unwrap())
				.unwrap()
				.xpect_eq(event);
		}
	}

	/// JSON has no non-finite numbers, so a `NaN` or infinite input crosses
	/// the wire as `null`, which is what the script sees.
	#[beet_core::test]
	fn non_finite_input_encodes_as_null() {
		ScriptRequest {
			input: value!([(f64::NAN), (f64::INFINITY)]),
			..request()
		}
		.to_line()
		.unwrap()
		.xpect_contains(r#""input":[null,null]"#);
	}

	/// The JS side emits `{"event":"output"}` with no `value` key for a script
	/// that produced no value, since `JSON.stringify` drops `undefined`. That
	/// must decode as an absent value, not a decode error.
	#[beet_core::test]
	fn a_missing_output_value_decodes_as_none() {
		ScriptEvent::from_line(r#"{"event":"output"}"#)
			.unwrap()
			.xpect_eq(ScriptEvent::Output { value: None });
	}

	/// The tags are the JS side's contract, so they are asserted literally: the
	/// bootstrap script writes these strings by hand.
	#[beet_core::test]
	fn wire_tags_are_stable() {
		ScriptEvent::Console {
			stream: ConsoleStream::Stdout,
			line: "hi".to_string(),
		}
		.to_line()
		.unwrap()
		.xpect_eq(r#"{"event":"console","stream":"stdout","line":"hi"}"#);
		ScriptEvent::World {
			call: Value::from_serde(WorldCall {
				id: 0,
				op: WorldOp::Entities {
					component: ReflectName::new("Name"),
				},
			})
			.unwrap(),
		}
		.to_line()
		.unwrap()
		.xpect_eq(
			r#"{"event":"world","call":{"id":0,"op":"entities","component":"Name"}}"#,
		);
	}
}
