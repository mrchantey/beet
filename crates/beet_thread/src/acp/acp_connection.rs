//! One end of an ACP connection: its messages read and written as lines of
//! JSON-RPC, and the requests awaiting their answers.
use agent_client_protocol_schema::v1::Error as AcpError;
use agent_client_protocol_schema::v1::RequestId;
use beet_core::exports::async_channel;
use beet_core::prelude::*;
use std::sync::Arc;
use std::sync::Mutex;

/// One end of an ACP connection, on the entity serving it: what it writes,
/// a line of JSON-RPC each, and the requests it sent awaiting their answers.
/// Either side's, since a client and an agent each send requests and
/// notifications and answer the other's.
#[derive(Clone, Component)]
pub struct AcpConnection {
	/// The lines written to the peer, in order.
	outgoing: async_channel::Sender<String>,
	/// The requests sent and not yet answered, and the id the next takes.
	pending: Arc<Mutex<Pending>>,
}

/// The requests an [`AcpConnection`] awaits answers to.
#[derive(Default)]
struct Pending {
	next_id: i64,
	answers: HashMap<RequestId, OnceValue<Result<Value, AcpError>>>,
}

/// One message read from the peer.
#[derive(Debug, Clone, PartialEq)]
pub enum AcpMessage {
	/// A request, answered by its id.
	Request {
		/// What the answer names.
		id: RequestId,
		/// The method asked, ie `session/prompt`.
		method: SmolStr,
		/// Its params, an empty map where the peer sent none.
		params: Value,
	},
	/// A notification, answered by nothing.
	Notification {
		/// The method, ie `session/cancel`.
		method: SmolStr,
		/// Its params, an empty map where the peer sent none.
		params: Value,
	},
	/// The answer to a request this end sent.
	Response {
		/// The request it answers.
		id: RequestId,
		/// Its result, or the error it failed with.
		result: Result<Value, AcpError>,
	},
}

/// Something the peer asks of this end ([`AcpConnection::next`]).
#[derive(Debug, Clone, PartialEq)]
pub struct AcpCall {
	/// What its answer names, `None` for a notification, answered by nothing.
	pub id: Option<RequestId>,
	/// The method, ie `session/prompt`.
	pub method: SmolStr,
	/// Its params, an empty map where the peer sent none.
	pub params: Value,
}

/// The peer answered a request with an error.
#[derive(Debug, Clone, thiserror::Error)]
#[error("the ACP peer refused `{method}`: {}", error.message)]
pub struct AcpRefusal {
	/// The method asked.
	pub method: SmolStr,
	/// The peer's error.
	pub error: AcpError,
}

impl AcpMessage {
	/// The message one line of JSON-RPC holds.
	///
	/// ## Errors
	///
	/// Errors where the line is not a JSON-RPC 2.0 object, ie a batch, which
	/// ACP never sends.
	pub fn parse(line: &str) -> Result<Self> {
		let Value::Map(mut map) = Value::parse_json(line)? else {
			bevybail!("an ACP message is a JSON-RPC object: {line}");
		};
		if map.get("jsonrpc").and_then(Value::as_str).ok() != Some("2.0") {
			bevybail!("an ACP message is JSON-RPC 2.0: {line}");
		}
		let id = map
			.remove("id")
			.map(Value::into_serde::<RequestId>)
			.transpose()?;
		let method = map
			.get("method")
			.and_then(Value::as_str)
			.ok()
			.map(SmolStr::from);
		let params = match map.remove("params") {
			Some(Value::Null) | None => Value::Map(default()),
			Some(params) => params,
		};
		match (method, id) {
			(Some(method), Some(id)) => Self::Request { id, method, params },
			(Some(method), None) => Self::Notification { method, params },
			(None, Some(id)) => {
				let result = match map.remove("error") {
					Some(error) => Err(error.into_serde::<AcpError>()?),
					None => Ok(map.remove("result").unwrap_or(Value::Null)),
				};
				Self::Response { id, result }
			}
			(None, None) => {
				bevybail!("an ACP message names a method or an id: {line}")
			}
		}
		.xok()
	}
}

impl AcpConnection {
	/// A connection writing each line to `outgoing`.
	pub fn new(outgoing: async_channel::Sender<String>) -> Self {
		Self {
			outgoing,
			pending: default(),
		}
	}

	/// Send the notification `method` with `params`.
	///
	/// ## Errors
	///
	/// Errors where `params` has no JSON form, or the peer has gone.
	pub fn notify(&self, method: &str, params: &impl Serialize) -> Result {
		let mut message = Self::envelope();
		message.insert("method", Value::str(method));
		message.insert("params", Value::from_serde(params)?);
		self.write(message)
	}

	/// Answer the request `id` with `result`.
	///
	/// ## Errors
	///
	/// Errors where the result has no JSON form, or the peer has gone.
	pub fn respond(
		&self,
		id: RequestId,
		result: Result<Value, AcpError>,
	) -> Result {
		let mut message = Self::envelope();
		message.insert("id", Value::from_serde(&id)?);
		match result {
			Ok(result) => message.insert("result", result),
			Err(error) => message.insert("error", Value::from_serde(&error)?),
		};
		self.write(message)
	}

	/// Send the request `method` with `params` and await its answer, its
	/// result read as a `T`.
	///
	/// ## Errors
	///
	/// Errors where the peer answers an error ([`AcpRefusal`]), its answer is
	/// no `T`, or the peer has gone before answering.
	pub async fn request<T: DeserializeOwned>(
		&self,
		method: &str,
		params: &impl Serialize,
	) -> Result<T> {
		let (answer, answered) = OnceValue::oneshot();
		let id = {
			let mut pending = self.pending.lock().unwrap();
			pending.next_id += 1;
			let id = RequestId::Number(pending.next_id);
			pending.answers.insert(id.clone(), answer);
			id
		};
		let mut message = Self::envelope();
		message.insert("id", Value::from_serde(&id)?);
		message.insert("method", Value::str(method));
		message.insert("params", Value::from_serde(params)?);
		self.write(message)?;
		match answered.wait().await {
			Ok(result) => result.into_serde::<T>(),
			Err(error) => Err(AcpRefusal {
				method: method.into(),
				error,
			}
			.into()),
		}
	}

	/// The next call of the peer read from its `lines`, each response before
	/// it handed to the request awaiting it and an unreadable line passed
	/// over. `None` once the lines end, whatever still awaits an answer then
	/// closed ([`Self::close`]).
	pub async fn next(
		&self,
		lines: &async_channel::Receiver<String>,
	) -> Option<AcpCall> {
		while let Ok(line) = lines.recv().await {
			let line = line.trim();
			if line.is_empty() {
				continue;
			}
			match AcpMessage::parse(line) {
				Ok(AcpMessage::Request { id, method, params }) => {
					return AcpCall {
						id: Some(id),
						method,
						params,
					}
					.xsome();
				}
				Ok(AcpMessage::Notification { method, params }) => {
					return AcpCall {
						id: None,
						method,
						params,
					}
					.xsome();
				}
				Ok(AcpMessage::Response { id, result }) => {
					if let Err(err) = self.receive(id, result) {
						warn!("{err}");
					}
				}
				Err(err) => warn!("an unreadable ACP message: {err}"),
			}
		}
		self.close();
		None
	}

	/// Hand the answer to the request `id` to whoever awaits it, refusing
	/// one this end never sent.
	///
	/// ## Errors
	///
	/// Errors where no request `id` is pending.
	pub fn receive(
		&self,
		id: RequestId,
		result: Result<Value, AcpError>,
	) -> Result {
		let answer = self.pending.lock().unwrap().answers.remove(&id);
		match answer {
			Some(answer) => {
				answer.signal(result);
				Ok(())
			}
			None => {
				bevybail!("the ACP peer answered `{id}`, which was never asked")
			}
		}
	}

	/// Close every request awaiting an answer, the peer having gone.
	pub fn close(&self) {
		let answers =
			core::mem::take(&mut self.pending.lock().unwrap().answers);
		for (id, answer) in answers {
			let mut error = AcpError::internal_error();
			error.message =
				format!("the ACP peer left before answering `{id}`");
			answer.signal(Err(error));
		}
	}

	/// A JSON-RPC 2.0 message with nothing in it yet.
	fn envelope() -> Map {
		let mut message = Map::default();
		message.insert("jsonrpc", Value::str("2.0"));
		message
	}

	/// Write `message` as one line.
	fn write(&self, message: Map) -> Result {
		self.outgoing
			.try_send(Value::Map(message).to_json_string())
			.map_err(|_| bevyhow!("the ACP peer has gone"))
	}
}
