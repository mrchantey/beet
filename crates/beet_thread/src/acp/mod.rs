//! A held thread as an agent of the [Agent Client Protocol], so an editor
//! speaking it, ie Zed, runs a beet agent as one of its own.
//!
//! An [`AcpServer`] is a facet of its entity's [`RunningSet`], selected by
//! `--server=acp`, serving the thread its [`HoldThread`] holds over stdio,
//! a line of JSON-RPC each way. Its connection, the requests it sent
//! awaiting answers, is an [`AcpConnection`] on its entity.
//!
//! # Sessions
//!
//! A session is a window ([`AcpSession`]) attending the server's held
//! thread, a child of the server, so a session is a thread and its id the
//! thread's.
//!
//! | Method | What it does |
//! | --- | --- |
//! | `initialize` | keeps the client's capabilities ([`AcpClient`]) and says the agent loads, lists and closes sessions |
//! | `session/new` | a window joins a new thread, which records the client's directory ([`Thread::directory`]) |
//! | `session/load` | a window joins the session's thread and sends every post of it before answering, taking over from a window already there |
//! | `session/list` | the threads in the folder the server's mount names, of the directory asked about |
//! | `session/prompt` | posts the prompt as the thread's first User actor, and answers once its turn ends |
//! | `session/cancel` | interrupts each turn the held thread takes until it waits on the person |
//! | `session/close` | ends a prompt in flight as cancelled, and the window leaves |
//!
//! A turn ends with [`StopReason::EndTurn`] once the person is waiting
//! again and has an answer after the prompt, or the behavior has finished,
//! and with [`StopReason::Cancelled`] once a cancelled one waits again. A
//! behavior ending in an error answers the prompt with it.
//!
//! # Updates
//!
//! What changes in a session's thread is sent as it is written, each post
//! once it changes ([`ThreadRecords::changed_since`]):
//!
//! | Post | Update |
//! | --- | --- |
//! | a User actor's text, but the session's own prompt | `user_message_chunk` |
//! | an Agent actor's text, refusal or error | `agent_message_chunk`, the text it grew by |
//! | an Agent actor's reasoning | `agent_thought_chunk`, the text it grew by |
//! | a tool call | `tool_call`, once, in progress |
//! | a tool's output | `tool_call_update`, completed, else failed |
//! | a [`Choice`] not yet chosen | a request, below |
//!
//! Each chunk names its post as its message id. A System actor's posts and
//! every other log send nothing.
//!
//! # Choices
//!
//! A choice is put to the client as a request, and the option chosen posted
//! as a [`Chosen`] by the thread's first User actor, which is all the
//! choice's asker waits on, so the first answer from any window stands:
//!
//! - a permission ([`AskPermission`]) is a `session/request_permission`
//!   about the call it gates, its details the call's content and each
//!   option the consent it gives;
//! - any other choice ([`AskChoice`]) is a form of one field whose options
//!   are the choice's (`elicitation/create`) where the client draws forms,
//!   else a `session/request_permission` whose options are the choice's.
//!
//! A choice the person dismisses posts nothing, leaving it to another
//! window.
//!
//! # Types
//!
//! The protocol's types are the published `agent-client-protocol-schema`
//! crate's, without its JSON schema, as it builds without tokio and for
//! wasm, read and written as beet's own json. Its runtime, the
//! `agent-client-protocol` crate, is not used: the connection is a
//! component and each request a task of its server's entity.
//!
//! # Limits
//!
//! - The MCP servers a client offers a session are not used, and named in a
//!   warning: an agent's tools are those its scene gives it.
//! - An image or audio in a prompt is left out, the agent advertising
//!   neither.
//!
//! [Agent Client Protocol]: https://agentclientprotocol.com
//! [`StopReason::EndTurn`]: agent_client_protocol_schema::v1::StopReason::EndTurn
//! [`StopReason::Cancelled`]: agent_client_protocol_schema::v1::StopReason::Cancelled
//! [`RunningSet`]: beet_action::prelude::RunningSet
mod acp_agent;
mod acp_connection;
mod acp_harness;
#[cfg(all(test, feature = "agent"))]
mod acp_harness_test;
mod acp_server;
mod acp_session;
#[cfg(all(test, feature = "agent"))]
mod acp_test;
pub use acp_connection::*;
pub use acp_harness::*;
pub use acp_server::*;
pub use acp_session::AcpSession;
pub(crate) use acp_session::send_session_updates;
pub(crate) use acp_session::settle_prompts;
