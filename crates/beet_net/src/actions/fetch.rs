//! The request leaf: [`Fetch`] sends a request when called, so a scene makes
//! one with no system of its own.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;

/// Sends a request to `url` when called, keeping the answer beside it as its
/// [`Response`], the body buffered, and passes on a success status, else
/// fails. A request that never got an answer, ie no network, fails with a
/// warning and keeps the last answer, so a polling behavior keeps polling.
///
/// ```bsx
/// <Sequence>
///   <Fetch bx:ref="example" url="http://example.com"/>
///   <Log message="example.com" value=$entity:example/Response.parts.status/>
/// </Sequence>
/// ```
#[action]
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn Fetch(
	/// The url requested.
	#[field]
	url: SmolStr,
	/// The request's method, `GET` by default.
	#[field]
	method: HttpMethod,
	cx: ActionContext,
) -> Result<Outcome> {
	let response = match Request::new(method, url.as_str()).send().await {
		Ok(response) => response,
		Err(err) => {
			warn!("fetch {url}: {err}");
			return Outcome::FAIL.xok();
		}
	};
	let (parts, body) = response.into_parts();
	let success = parts.status.is_success();
	cx.caller
		.insert(Response::from_parts(parts, body.into_bytes().await?))
		.await?;
	match success {
		true => Outcome::PASS,
		false => Outcome::FAIL,
	}
	.xok()
}

impl Fetch {
	/// A `GET` of `url`.
	pub fn get(url: impl Into<SmolStr>) -> Self {
		Self {
			url: url.into(),
			method: HttpMethod::Get,
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A `data:` url answers in process, so the leaf passes and keeps the
	/// answer with no network.
	#[beet_core::test]
	async fn keeps_the_answer() {
		let mut world = AsyncPlugin::world();
		let entity = world.spawn(Fetch::get("data:text/plain,hello")).id();
		world
			.entity_mut(entity)
			.call::<(), Outcome>(())
			.await
			.unwrap()
			.xpect_eq(Outcome::PASS);
		let response = world.entity(entity).get::<Response>().unwrap();
		response.status().xpect_eq(StatusCode::OK);
		response
			.body
			.as_bytes()
			.unwrap()
			.as_ref()
			.xpect_eq(b"hello".as_slice());
	}

	/// A request with no answer fails rather than erroring.
	#[beet_core::test]
	async fn unanswered_fails() {
		AsyncPlugin::world()
			.spawn(Fetch::get("http://127.0.0.1:1/"))
			.call::<(), Outcome>(())
			.await
			.unwrap()
			.xpect_eq(Outcome::FAIL);
	}
}
