//! [`RealtimeApi`], OpenAI's Realtime API over http.
use crate::realtime::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// OpenAI's Realtime API over http ([guide]): a WebRTC call's sdp exchange,
/// and the ephemeral key a browser calls with, minted where the real key
/// is kept.
///
/// [guide]: https://platform.openai.com/docs/guides/realtime-webrtc
pub struct RealtimeApi;

impl RealtimeApi {
	/// The record the api key is read from, as every OpenAI provider's is.
	pub const AUTH_ENV: &str = "OPENAI_API_KEY";
	/// Where a call's sdp offer is posted.
	pub const CALLS_URL: &str = "https://api.openai.com/v1/realtime/calls";
	/// Where an ephemeral key is minted.
	pub const CLIENT_SECRETS_URL: &str =
		"https://api.openai.com/v1/realtime/client_secrets";

	/// Open a call with an api key: the sdp offer and the session settings
	/// as a form, answering the sdp answer.
	///
	/// ## Errors
	///
	/// Errors when the provider refuses the call, ie the key or a setting.
	pub async fn create_call(
		offer: &str,
		session: &RealtimeSession,
		key: &str,
	) -> Result<String> {
		let (content_type, body) = Multipart::default()
			.with_part(
				MultipartPart::new(MediaBytes::new(
					Self::sdp(),
					offer.to_string(),
				))
				.with_name("sdp"),
			)
			.with_part(
				MultipartPart::new(MediaBytes::new(
					MediaType::Json,
					json_ext::to_string(session)?,
				))
				.with_name("session"),
			)
			.encode_form();
		Request::post(Self::CALLS_URL)
			.with_auth_bearer(key)
			.with_header_raw("content-type", &content_type)
			.with_body(body)
			.xmap(Self::answer)
			.await
	}

	/// Open a call with an ephemeral key, which carries its session: the
	/// bare sdp offer, answering the sdp answer.
	///
	/// ## Errors
	///
	/// Errors when the provider refuses the call, ie the key has expired.
	pub async fn create_call_ephemeral(
		offer: &str,
		ephemeral_key: &str,
	) -> Result<String> {
		Request::post(Self::CALLS_URL)
			.with_auth_bearer(ephemeral_key)
			.with_content_type(Self::sdp())
			.with_body(offer.to_string())
			.xmap(Self::answer)
			.await
	}

	/// Mint an ephemeral key for `session` with the api key `key`, for a
	/// browser to call with ([`Self::create_call_ephemeral`]) while the api
	/// key stays where it is kept. It expires in ten minutes.
	///
	/// ## Errors
	///
	/// Errors when the provider refuses the key or the session.
	pub async fn client_secret(
		session: &RealtimeSession,
		key: &str,
	) -> Result<String> {
		Request::post(Self::CLIENT_SECRETS_URL)
			.with_auth_bearer(key)
			.with_json_body(
				&value!({ "session": Value::from_serde(session)? }),
			)?
			.send()
			.await?
			.into_result()
			.await?
			.into_value()
			.await?
			.field("value")?
			.as_str()?
			.to_string()
			.xok()
	}

	fn sdp() -> MediaType { MediaType::Other("application/sdp".into()) }

	/// The sdp answer `request` is answered with.
	async fn answer(request: Request) -> Result<String> {
		request.send().await?.into_result().await?.text().await
	}
}

#[cfg(test)]
mod test {
	use crate::realtime::*;
	use beet_core::prelude::*;

	/// The provider reads the whole session a voice opens with, refusing a
	/// model or a setting it does not know. Minting a key costs nothing.
	#[beet_core::test]
	#[ignore = "calls the provider"]
	async fn mints_an_ephemeral_key() {
		let key = env_ext::var(RealtimeApi::AUTH_ENV).unwrap();
		RealtimeApi::client_secret(
			&RealtimeStreamer {
				voice: "marin".into(),
				..default()
			}
			.session(Some("Be brief.".into()), &[])
			.unwrap(),
			&key,
		)
		.await
		.unwrap()
		.xpect_starts_with("ek_");
	}
}
