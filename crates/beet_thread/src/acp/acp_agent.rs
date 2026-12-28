//! The methods an [`AcpServer`] answers, each the agent's side of the
//! protocol, mapped in the [`acp`](crate::acp) module docs.
use crate::prelude::*;
use agent_client_protocol_schema::ProtocolVersion;
use agent_client_protocol_schema::v1::AGENT_METHOD_NAMES;
use agent_client_protocol_schema::v1::AgentCapabilities;
use agent_client_protocol_schema::v1::AuthenticateResponse;
use agent_client_protocol_schema::v1::CancelNotification;
use agent_client_protocol_schema::v1::CloseSessionRequest;
use agent_client_protocol_schema::v1::CloseSessionResponse;
use agent_client_protocol_schema::v1::ContentBlock;
use agent_client_protocol_schema::v1::EmbeddedResourceResource;
use agent_client_protocol_schema::v1::Error as AcpError;
use agent_client_protocol_schema::v1::Implementation;
use agent_client_protocol_schema::v1::InitializeRequest;
use agent_client_protocol_schema::v1::InitializeResponse;
use agent_client_protocol_schema::v1::ListSessionsRequest;
use agent_client_protocol_schema::v1::ListSessionsResponse;
use agent_client_protocol_schema::v1::LoadSessionRequest;
use agent_client_protocol_schema::v1::LoadSessionResponse;
use agent_client_protocol_schema::v1::McpServer;
use agent_client_protocol_schema::v1::NewSessionRequest;
use agent_client_protocol_schema::v1::NewSessionResponse;
use agent_client_protocol_schema::v1::PromptCapabilities;
use agent_client_protocol_schema::v1::PromptRequest;
use agent_client_protocol_schema::v1::PromptResponse;
use agent_client_protocol_schema::v1::SessionCapabilities;
use agent_client_protocol_schema::v1::SessionCloseCapabilities;
use agent_client_protocol_schema::v1::SessionId;
use agent_client_protocol_schema::v1::SessionInfo;
use agent_client_protocol_schema::v1::SessionListCapabilities;
use beet_core::prelude::*;
use std::path::PathBuf;

impl AcpServer {
	/// Answer the request `method` with `params` on the server `server`.
	pub(super) async fn answer(
		server: &AsyncEntity,
		method: &str,
		params: Value,
	) -> Result<Value, AcpError> {
		let names = &AGENT_METHOD_NAMES;
		let answer = if method == names.initialize {
			Self::initialize(server, read(params)?).await
		} else if method == names.authenticate {
			// no auth method is offered, so a client asking needs none
			Value::from_serde(&AuthenticateResponse::default())
		} else if method == names.session_new {
			Self::new_session(server, read(params)?).await
		} else if method == names.session_load {
			Self::load_session(server, read(params)?).await
		} else if method == names.session_list {
			Self::list_sessions(server, read(params)?).await
		} else if method == names.session_prompt {
			Self::prompt(server, read(params)?).await
		} else if method == names.session_close {
			Self::close_session(server, read(params)?).await
		} else {
			return Err(AcpError::method_not_found());
		};
		answer.map_err(|err| {
			// a missing session is the client's to know, by its own code
			match err.downcast_ref::<UnknownSession>() {
				Some(UnknownSession(id)) => {
					AcpError::session_not_found(id.clone())
				}
				None => internal(err),
			}
		})
	}

	/// Act on the notification `method` with `params`, ignoring one this
	/// agent has no use for, as JSON-RPC allows.
	pub(super) async fn notified(
		server: &AsyncEntity,
		method: &str,
		params: Value,
	) -> Result {
		if method == AGENT_METHOD_NAMES.session_cancel {
			let cancel = params.into_serde::<CancelNotification>()?;
			AcpSession::cancel(server, cancel.session_id).await
		} else {
			Ok(())
		}
	}

	/// `initialize`: keep what the client can do, and say what this agent
	/// can, speaking the first protocol version whatever the client asks.
	async fn initialize(
		server: &AsyncEntity,
		request: InitializeRequest,
	) -> Result<Value> {
		server
			.insert(AcpClient {
				capabilities: request.client_capabilities,
			})
			.await?;
		let capabilities = AgentCapabilities::new()
			.load_session(true)
			.prompt_capabilities(
				PromptCapabilities::new().embedded_context(true),
			)
			.session_capabilities(
				SessionCapabilities::new()
					.list(SessionListCapabilities::new())
					.close(SessionCloseCapabilities::new()),
			);
		Value::from_serde(
			&InitializeResponse::new(ProtocolVersion::V1)
				.agent_capabilities(capabilities)
				.agent_info(Implementation::new(
					"beet",
					env!("CARGO_PKG_VERSION"),
				)),
		)
	}

	/// `session/new`: a window joining a new thread, which records the
	/// directory the client works in.
	async fn new_session(
		server: &AsyncEntity,
		request: NewSessionRequest,
	) -> Result<Value> {
		warn_unused(&request.mcp_servers);
		let id = AcpSession::create(server, &request.cwd).await?;
		Value::from_serde(&NewSessionResponse::new(id))
	}

	/// `session/load`: a window joining the thread the session is, which
	/// replays every post of it before answering.
	async fn load_session(
		server: &AsyncEntity,
		request: LoadSessionRequest,
	) -> Result<Value> {
		warn_unused(&request.mcp_servers);
		AcpSession::load(server, request.session_id).await?;
		Value::from_serde(&LoadSessionResponse::new())
	}

	/// `session/list`: the threads in the folder the server's mount names,
	/// newest first, those of the directory the client asks about where it
	/// names one. A thread recording none is in the process's own.
	async fn list_sessions(
		server: &AsyncEntity,
		request: ListSessionsRequest,
	) -> Result<Value> {
		let own = current_dir();
		let mut threads = AcpSession::threads(server).await?;
		threads.sort_by_key(|thread| core::cmp::Reverse(thread.id()));
		let sessions = threads
			.into_iter()
			.map(|thread| {
				let cwd = match thread.directory() {
					Some(directory) => PathBuf::from(directory.as_str()),
					None => own.clone(),
				};
				SessionInfo::new(SessionId::new(thread.id().to_string()), cwd)
			})
			.filter(|info| {
				request.cwd.as_ref().is_none_or(|asked| *asked == info.cwd)
			})
			.collect();
		Value::from_serde(&ListSessionsResponse::new(sessions))
	}

	/// `session/prompt`: post the prompt in the session's thread and answer
	/// once the turn it began has ended, with why.
	async fn prompt(
		server: &AsyncEntity,
		request: PromptRequest,
	) -> Result<Value> {
		let text = prompt_text(&request.prompt);
		let reason =
			AcpSession::prompt(server, request.session_id, text).await?;
		Value::from_serde(&PromptResponse::new(reason))
	}

	/// `session/close`: the session's window leaves its thread.
	async fn close_session(
		server: &AsyncEntity,
		request: CloseSessionRequest,
	) -> Result<Value> {
		AcpSession::close(server, request.session_id).await?;
		Value::from_serde(&CloseSessionResponse::new())
	}
}

/// A session id naming no session of the server, answered as the
/// protocol's own error for it.
#[derive(Debug)]
pub(super) struct UnknownSession(pub SessionId);

impl core::fmt::Display for UnknownSession {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "no session `{}`", self.0)
	}
}

impl core::error::Error for UnknownSession {}

/// The params of a request read as a `T`, else the protocol's error for
/// params it cannot read.
pub(super) fn read<T: DeserializeOwned>(params: Value) -> Result<T, AcpError> {
	params.into_serde::<T>().map_err(|err| {
		let mut error = AcpError::invalid_params();
		error.message = format!("{}: {err}", error.message);
		error
	})
}

/// `err` as the protocol's internal error, its message beet's.
pub(super) fn internal(err: BevyError) -> AcpError {
	let mut error = AcpError::internal_error();
	error.message = err.to_string();
	error
}

/// The text of a prompt's blocks, each on its own paragraph: a text as it
/// is, a link by its uri and an embedded text resource by its text. An
/// image or audio, which the agent does not advertise, is left out.
fn prompt_text(prompt: &[ContentBlock]) -> String {
	prompt
		.iter()
		.filter_map(|block| match block {
			ContentBlock::Text(text) => text.text.clone().xsome(),
			ContentBlock::ResourceLink(link) => link.uri.clone().xsome(),
			ContentBlock::Resource(resource) => match &resource.resource {
				EmbeddedResourceResource::TextResourceContents(text) => {
					format!("{}\n\n{}", text.uri, text.text).xsome()
				}
				_ => None,
			},
			_ => None,
		})
		.collect::<Vec<_>>()
		.join("\n\n")
}

/// Say which of the tool servers a client offers a session go unused: an
/// agent's tools are those its scene gives it.
fn warn_unused(servers: &[McpServer]) {
	if servers.is_empty() {
		return;
	}
	let names = servers
		.iter()
		.map(|server| match server {
			McpServer::Stdio(server) => server.name.as_str(),
			McpServer::Http(server) => server.name.as_str(),
			McpServer::Sse(server) => server.name.as_str(),
			_ => "one of a kind beet does not know",
		})
		.collect::<Vec<_>>()
		.join(", ");
	warn!(
		"the client's MCP servers are not used, an agent's tools being its \
		 scene's: {names}"
	);
}

/// The process's working directory, the root on a runtime without one.
fn current_dir() -> PathBuf {
	#[cfg(not(target_arch = "wasm32"))]
	if let Ok(cwd) = std::env::current_dir() {
		return cwd;
	}
	PathBuf::from("/")
}
