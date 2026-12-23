use crate::prelude::*;
use beet_core::prelude::*;

/// A GraphQL vendor's calls, over an [`ApiClient`].
///
/// The client's [`ReplyReader`] is asked of the whole reply first, so it
/// refuses there only a reply with no `data`. It is then asked of each error
/// beside the data alone, as a body `{"errors": [..]}` of that one, and an
/// error it does not know is [`ApiFailureKind::Unknown`] under its own
/// `extensions.code`.
#[derive(Clone)]
pub struct GraphQlClient {
	/// The client every call is sent through.
	pub api: ApiClient,
	/// The endpoint's path under the client's base, empty for the base itself.
	pub path: SmolStr,
}

/// What a GraphQL call answered.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphQlReply<T> {
	/// The data, a field that was refused reading as absent.
	pub data: T,
	/// What was refused beside the data, each `field` the path to it where the
	/// vendor blames no argument, ie `customer.email`.
	pub refused: Vec<ApiFailure>,
}

#[derive(Deserialize)]
#[serde(bound = "T: DeserializeOwned")]
struct Envelope<T> {
	#[serde(default = "Option::default")]
	data: Option<T>,
	#[serde(default)]
	errors: Option<Vec<Value>>,
}

impl GraphQlClient {
	/// Send `document` with `variables`, naming it `operation`.
	///
	/// ## Errors
	/// Fails where no `data` came, and as the refusal where one emptied every
	/// field and `T` must have one. Any other beside data is answered with it,
	/// for the caller to weigh: a hidden field reads as `None`, and is an
	/// error where writing that `None` onward would erase something.
	pub async fn send<T: DeserializeOwned>(
		&self,
		operation: &'static str,
		document: &'static str,
		variables: Value,
		resend: Resend,
	) -> Result<GraphQlReply<T>> {
		let request = Request::with_json(
			self.path.as_str(),
			&value!({
				"query": document,
				"operationName": operation,
				"variables": variables,
			}),
		)?;
		let response = self.api.send(operation, request, resend).await?;
		// the errors first: a reply with no data need not hold a `T`
		let Envelope { data, errors } = response.json::<Envelope<Value>>()?;
		let refused = errors
			.unwrap_or_default()
			.into_iter()
			.map(|error| self.refusal(operation, &response, error))
			.collect::<Vec<_>>();
		if data.as_ref().is_none_or(Value::is_null) {
			let failure = refused.into_iter().next().unwrap_or_else(|| {
				ApiFailure::new(
					ApiFailureKind::Invalid,
					"the answer holds neither data nor an error",
				)
			});
			return Err(response.error(failure).into());
		}
		// a refused field is emptied, so data of nothing else is why it holds no
		// `T` that must have one
		let is_emptied = data
			.and_then(|data| {
				data.as_map()
					.ok()
					.map(|data| data.values().all(Value::is_null))
			})
			.unwrap_or_default();
		let data = match (response.json::<Envelope<T>>(), refused.first()) {
			(Ok(envelope), _) => envelope.data,
			(Err(_), Some(failure)) if is_emptied => {
				return Err(response.error(failure.clone()).into());
			}
			(Err(err), _) => return Err(err),
		};
		let Some(data) = data else {
			return Err(response
				.error(ApiFailure::new(
					ApiFailureKind::Invalid,
					"the answer holds no data",
				))
				.into());
		};
		GraphQlReply { data, refused }.xok()
	}

	/// What one of a reply's `errors` says.
	fn refusal(
		&self,
		operation: &str,
		response: &ApiResponse,
		error: Value,
	) -> ApiFailure {
		let text = |value: Option<&Value>| match value {
			Some(Value::Str(text)) => text.clone(),
			Some(value @ (Value::Int(_) | Value::Uint(_))) => {
				value.to_json_string().into()
			}
			_ => SmolStr::default(),
		};
		let code = text(
			error
				.get("extensions")
				.and_then(|extensions| extensions.get("code")),
		);
		let message = text(error.get("message")).to_string();
		let path = error.get("path").and_then(|path| path.as_list().ok()).map(
			|path| {
				path.iter()
					.map(|part| text(Some(part)).to_string())
					.collect::<Vec<_>>()
					.join(".")
					.xmap(SmolStr::from)
			},
		);
		let body = value!({ "errors": [error] }).to_json_string();
		let mut failure = self
			.api
			.reader()
			.read(
				operation,
				response.status(),
				response.headers(),
				body.as_bytes(),
			)
			.unwrap_or_else(|| ApiFailure {
				code,
				..ApiFailure::new(ApiFailureKind::Unknown, message)
			});
		failure.field = failure.field.or(path);
		failure
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use std::sync::Arc;

	#[derive(Debug, PartialEq, Deserialize)]
	struct Data {
		name: Option<SmolStr>,
	}

	fn client(answer: &'static str) -> GraphQlClient {
		GraphQlClient {
			api: ApiClient::new(
				"beetmania",
				Url::parse("https://api.beet.example/graphql").unwrap(),
				Arc::new(NoAuth),
				StatusReader,
			)
			.with_transport(Arc::new(move |request| {
				Box::pin(async move {
					request
						.url()
						.to_string()
						.xpect_eq("https://api.beet.example/graphql");
					let sent = request.body.into_json::<Value>().await?;
					sent["operationName"].as_str()?.xpect_eq("Shop");
					sent["variables"]["id"].as_u64()?.xpect_eq(7);
					Response::with_json_str(answer).xok()
				})
			})),
			path: "".into(),
		}
	}

	async fn send(answer: &'static str) -> Result<GraphQlReply<Data>> {
		client(answer)
			.send(
				"Shop",
				"query Shop($id: ID!) { shop(id: $id) { name } }",
				value!({ "id": 7 }),
				Resend::Safe,
			)
			.await
	}

	/// An error beside data is answered with it, naming the field hidden.
	#[beet_core::test]
	async fn answers_refusals_beside_data() {
		let reply = send(
			r#"{"data": {"name": null}, "errors": [{"message": "hidden",
				"path": ["shop", "name"],
				"extensions": {"code": "ACCESS_DENIED"}}]}"#,
		)
		.await
		.unwrap();
		reply.data.name.xpect_none();
		let refused = &reply.refused[0];
		refused.code.as_str().xpect_eq("ACCESS_DENIED");
		refused.field.as_deref().xpect_eq(Some("shop.name"));
	}

	/// A field emptied where the data must have it is what refused it.
	#[beet_core::test]
	async fn fails_as_the_field_refused() {
		#[derive(Debug, Deserialize)]
		struct Whole {
			#[expect(unused)]
			shop: Data,
		}
		client(
			r#"{"data": {"shop": null}, "errors": [{"message": "no access",
				"extensions": {"code": "ACCESS_DENIED"}}]}"#,
		)
		.send::<Whole>("Shop", "query Shop", value!({ "id": 7 }), Resend::Safe)
		.await
		.unwrap_err()
		.downcast_ref::<ApiError>()
		.unwrap()
		.failure
		.code
		.as_str()
		.xpect_eq("ACCESS_DENIED");
	}

	/// A reply with no data is its error.
	#[beet_core::test]
	async fn fails_without_data() {
		for answer in [
			r#"{"data": null, "errors": [{"message": "no such shop"}]}"#,
			r#"{"errors": [{"message": "no such shop"}]}"#,
		] {
			send(answer)
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("beetmania `Shop`")
				.xpect_contains("no such shop");
		}
	}
}
