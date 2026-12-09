//! Implementation of the [OpenResponses Specification](https://www.openresponses.org/specification).
//!
//! ## Comparison
//!
//!
//! ### `async-openai`
//! This crate provides clean type exports of the openai responses spec,
//! but that contains a lot of openai opinions that supporting would cause vendor-lockin,
//! for example the openai-specific provider tools.
//!
//! ### `openresponses`
//! This crate is more of an auto-generated approach, we're tailoring with helper functions etc.
//!
//! OpenResponses is an open-source specification for building **multi-provider,
//! interoperable LLM interfaces**. It defines a shared schema for calling language
//! models, streaming results, and composing agentic workflows—independent of provider.
//!
//! While OpenResponses provides an [openapi spec](https://www.openresponses.org/openapi/openapi.json),
//! we do not autogenerate these types, and instead use language models to generate and maintain them
//! for higher quality documentation and rusty ergonomics.
//!
//! # Key Concepts
//!
//! ## Items
//!
//! **Items** are the fundamental unit of context in OpenResponses. They represent
//! atomic units of model output, tool invocation, or reasoning state. Items are
//! bidirectional—they can be provided as inputs or received as outputs.
//!
//! Each item type has a defined schema discriminated by the `type` field:
//! - [`OutputItem::Message`]: Text messages from the model
//! - [`OutputItem::FunctionCall`]: Tool invocations with arguments
//! - [`OutputItem::Reasoning`]: Model reasoning traces (for reasoning models)
//!
//! ## Streaming
//!
//! When `stream: true` is set, responses arrive as Server-Sent Events (SSE).
//! Events are either **state transitions** (`response.completed`) or **deltas**
//! (`response.output_text.delta`). See [`streaming`] for all 24 event types.
//!
//! ## Agentic Loop
//!
//! The model can reason, invoke tools, and generate responses in a loop. For
//! externally-hosted tools (functions), control yields back to the developer
//! who must execute the function and return results in a follow-up request.
//!
//! # Module Organization
//!
//! - [`request`]: Types for constructing API requests
//! - [`response`]: Types for parsing API responses
//! - [`streaming`]: Types for Server-Sent Event streaming
//!
//! Common types are re-exported at the module level for convenience.
//!
//! # Example: Non-Streaming Request
//!
//! ```no_run
//! use beet_thread::prelude::*;
//! use beet_core::prelude::*;
//! use beet_net::prelude::*;
//!
//! # async fn example() -> Result<()> {
//! // the key a streamer reads per request, here from the launch's environment
//! let key = SecretStore::new(EnvSecretStore)
//!     .get(&SecretRef::new(OpenAiProvider::AUTH_ENV))
//!     .await?
//!     .ok_or_else(|| bevyhow!("no OPENAI_API_KEY"))?;
//!
//! let body = o11s::RequestBody::new("gpt-4o-mini")
//!     .with_simple_input("Say hello in exactly 3 words.");
//!
//! let response = Request::post(o11s::RequestBody::OPENAI_URL)
//!     .with_auth_bearer(key.expose())
//!     .with_json_body(&body)?
//!     .send()
//!     .await?
//!     .into_result()
//!     .await?
//!     .json::<o11s::ResponseBody>()
//!     .await?;
//!
//! assert_eq!(response.status, o11s::response::Status::Completed);
//! println!("Response: {}", response.first_text().unwrap_or_default());
//! # Ok(())
//! # }
//! ```
//!
//! # Example: Streaming Request
//!
//! ```no_run
//! use beet_thread::prelude::*;
//! use beet_core::prelude::*;
//! use beet_net::prelude::*;
//!
//! # async fn example() -> Result<()> {
//! let body = o11s::RequestBody::new(OllamaProvider::DEFAULT_12GB)
//!     .with_simple_input("Write a haiku.")
//!     .with_stream(true);
//!
//! let mut stream = Request::post(OllamaProvider::RESPONSES_URL)
//!     .with_json_body(&body)?
//!     .send()
//!     .await?
//!     .event_source_raw()
//!     .await?;
//!
//! while let Some(Ok(event)) = stream.next().await {
//!     if event.data == "[DONE]" { break; }
//!     print!("{}", event.data);
//! }
//! # Ok(())
//! # }
//! ```

mod content;
mod enums;
mod item;
mod tool;
mod usage;

/// Request types for the OpenResponses API.
pub mod request;

/// Response types for the OpenResponses API.
pub mod response;

/// Streaming event types for the OpenResponses API.
pub mod streaming;

// Re-export common types at the module level
pub use content::*;
pub use enums::*;
pub use item::*;
pub use streaming::StreamingEvent;
pub use tool::*;
pub use usage::*;

// Re-export the main body types with clearer names
pub use request::RequestBody;
pub use response::Body as ResponseBody;
