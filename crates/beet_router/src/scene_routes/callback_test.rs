//! What every runtime is tested with as it works for a user whose devices are
//! off: a vendor's callback and a timer, authored as registered actions so a
//! Worker's document declares them as the native tests do, and [`MockVendor`],
//! the vendor.
//!
//! The vendor is shaped as WhatsApp is: one address takes every message of one
//! application, signed over its body by the application's secret, each naming
//! the phone number it came to, which an account proves it holds by a token of
//! the vendor's own.
use beet_core::prelude::*;
use beet_net::exports::bytes::Bytes;
use beet_net::prelude::*;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;

const NOTES: &str = "org.beet.beetmania.note";

/// The gate of a [`MockVendor`] at `url`, for the callback on its entity.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = CallbackTestGate::on_add)]
pub struct CallbackTestGate {
	/// Where the vendor's api answers.
	pub url: SmolStr,
}

impl CallbackTestGate {
	/// The vendor.
	pub const VENDOR: &'static str = "whatsapp";
	/// The application this is there.
	pub const APPLICATION: &'static str = "100200300";
	/// What the vendor signs a callback with, the application's own.
	pub const SIGNING: &'static str = "the application's signing secret";
	/// What the vendor says as it first asks whether a callback answers.
	pub const VERIFY: &'static str = "the word agreed on";
	/// The header of a callback's signature.
	pub const SIGNATURE: &'static str = "x-hub-signature-256";

	fn on_add(mut world: DeferredWorld, cx: HookContext) {
		let gate = world.get::<Self>(cx.entity).unwrap().clone();
		world
			.commands()
			.entity(cx.entity)
			.insert(CallbackGate::new(gate));
	}

	/// The header `body` is signed by.
	pub fn sign(body: &[u8]) -> String {
		let mac = HmacSha256::sign(Self::SIGNING.as_bytes(), body);
		format!("sha256={}", digest_ext::to_hex(&mac))
	}

	/// The messages `body` tells of, by the number each came to.
	fn deliveries(body: &Value) -> Vec<CallbackDelivery> {
		let list = |value: &Value, name: &str| {
			value[name].as_list().ok().cloned().unwrap_or_default()
		};
		list(body, "entry")
			.iter()
			.flat_map(|entry| list(entry, "changes"))
			.flat_map(|change| {
				let value = &change["value"];
				let name = value["metadata"]["phone_number_id"]
					.as_str()
					.unwrap_or_default()
					.xmap(SmolStr::from);
				list(value, "messages").into_iter().map(move |message| {
					CallbackDelivery {
						id: message["id"].as_str().unwrap_or_default().into(),
						name: name.clone(),
						body: message,
					}
				})
			})
			.collect()
	}
}

impl CallbackProvider for CallbackTestGate {
	fn id(&self) -> SmolStr { Self::VENDOR.into() }

	fn patience(&self) -> Duration { Duration::from_secs(4) }

	fn read(
		&self,
		request: RequestParts,
		body: Bytes,
		_arrived: Timestamp,
	) -> SendBoxedFuture<Result<CallbackRead>> {
		Box::pin(async move {
			if *request.method() == HttpMethod::Get {
				let is_known =
					request.get_param("hub.verify_token") == Some(Self::VERIFY);
				let challenge = request
					.get_param("hub.challenge")
					.unwrap_or_default()
					.to_string();
				return match is_known {
					true => CallbackRead::Answer(Response::ok_text(challenge)),
					false => {
						return Err(HttpError::from_status(
							StatusCode::UNAUTHORIZED,
						)
						.into());
					}
				}
				.xok();
			}
			let is_signed = request
				.headers()
				.first_raw(Self::SIGNATURE)
				.and_then(|header| header.strip_prefix("sha256="))
				.and_then(|mac| digest_ext::from_hex(mac).ok())
				.is_some_and(|mac| {
					HmacSha256::verify(Self::SIGNING.as_bytes(), &body, &mac)
				});
			if !is_signed {
				return Err(
					HttpError::from_status(StatusCode::UNAUTHORIZED).into()
				);
			}
			CallbackRead::Deliveries(Self::deliveries(
				&MediaType::Json.deserialize(&body)?,
			))
			.xok()
		})
	}

	fn application(&self) -> SmolStr { Self::APPLICATION.into() }

	fn prove(
		&self,
		token: SecretValue,
	) -> SendBoxedFuture<Result<CallbackProof>> {
		let url = self.url.clone();
		Box::pin(async move {
			Request::get(format!("{url}/phone_numbers"))
				.with_auth_bearer(token.expose())
				.send()
				.await?
				.into_result()
				.await?
				.json::<Value>()
				.await?
				.xmap(|answer| CallbackProof {
					application: answer["app_id"]
						.as_str()
						.unwrap_or_default()
						.into(),
					names: answer["phone_numbers"]
						.as_list()
						.into_iter()
						.flatten()
						.filter_map(|name| name.as_str().ok())
						.map(SmolStr::from)
						.collect(),
				})
				.xok()
		})
	}
}

/// Answers a message that came for its account: keeps it as a note, answered
/// through the vendor once and marked `done` where the vendor is known to have
/// sent it.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(PartitionAction = PartitionAction::Callback)]
pub async fn CallbackTestAnswer(
	cx: ActionContext<Request>,
) -> Result<Response> {
	let store = PartitionScope::of(&cx.input)?.store().clone();
	let account = BackgroundAccount::of(&cx.input)?;
	let url = cx
		.caller
		.get::<CallbackTestGate, _>(|gate| gate.url.clone())
		.await?;
	let delivery = cx
		.take()
		.into_parts()
		.1
		.into_json::<CallbackDelivery>()
		.await?;
	let text = delivery.body["text"]["body"].as_str().unwrap_or_default();
	let token = account
		.secret(CallbackGate::token_label(CallbackTestGate::VENDOR))
		.get()
		.await?
		.ok_or_else(|| bevyhow!("the vendor's token is gone"))?;
	let sent = account
		.once(&format!("answer {}", delivery.id), || async {
			Request::post(format!("{url}/{}/messages", delivery.name))
				.with_auth_bearer(token.expose())
				.with_json_body(&value!({
					"to": (delivery.body["from"].clone()),
					"text": (format!("Got: {text}")),
				}))?
				.send()
				.await?
				.into_result()
				.await?
				.json::<Value>()
				.await
		})
		.await?;
	put_note(&store, text, matches!(sent, OnceAnswer::Done(_))).await?;
	Response::ok().xok()
}

/// Asks to be woken in as many `millis` as its body says, then keeps a note as
/// it is.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(PartitionAction = PartitionAction::Account)]
pub async fn CallbackTestRemind(
	cx: ActionContext<Request>,
) -> Result<Response> {
	let scope = PartitionScope::of(&cx.input)?.clone();
	let path = cx.input.path_string();
	if cx.input.extensions.get::<Wake>().is_some() {
		put_note(scope.store(), "reminded", true).await?;
	} else {
		let body = cx.take().into_parts().1.into_json::<Value>().await?;
		let wait = Duration::from_millis(body["millis"].as_u64()?);
		scope.wake(Wake::new(path, Timestamp::now() + wait))?;
	}
	Response::ok().xok()
}

async fn put_note(store: &TableStore, title: &str, done: bool) -> Result {
	let row = Row::from_serde(&value!({
		"$type": NOTES,
		"title": title,
		"done": done,
	}))?;
	store
		.put(
			NOTES,
			StoredRow::new(Tid::now().to_string().as_str(), row)?,
			default(),
		)
		.await
		.map(|_| ())
}

/// Registers the actions and the gate, so a document declares them.
pub(crate) fn install(app: &mut App) {
	app.register_type::<CallbackTestGate>()
		.register_type::<CallbackTestAnswer>()
		.register_type::<CallbackTestRemind>();
}

/// The vendor, served on this machine.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub struct MockVendor {
	/// Where its api answers.
	pub url: String,
	state: Arc<std::sync::Mutex<MockVendorState>>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct MockVendorState {
	/// The number each token acts for.
	numbers: Vec<(String, SmolStr)>,
	/// The tokens issued to an application of somebody else's.
	elsewhere: Vec<String>,
	/// The text of each message sent, by the number it is from.
	sent: Vec<(SmolStr, String)>,
	/// The number whose messages it sends and answers nobody of.
	held: Option<SmolStr>,
	/// What it answers the next message with, and whether it sends it still.
	next: Option<(StatusCode, bool)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl MockVendor {
	/// One at `port`, any port where that is `0`.
	pub fn spawn(port: u16) -> Self {
		let state = Arc::<std::sync::Mutex<MockVendorState>>::default();
		let answering = state.clone();
		let (server, on_spawn) =
			HttpServer::bind_loopback_at(port, HttpServer::start_mini_on)
				.unwrap();
		let url = server.local_url();
		std::thread::spawn(move || {
			let mut app = App::new();
			app.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin));
			app.world_mut().spawn((server, on_spawn, children![
				exchange_ext::handler_async(move |request: Request| {
					let state = answering.clone();
					async move {
						Self::answer(&state, request)
							.await
							.unwrap_or_else(|err| err.into_response())
					}
				})
			]));
			app.run();
		});
		Self { url, state }
	}

	/// `token` acts for the phone number `number` from here.
	pub fn give(&self, token: &str, number: &str) {
		self.state().numbers.push((token.into(), number.into()));
	}

	/// `token` acts for `number` from here, as another application does.
	pub fn give_elsewhere(&self, token: &str, number: &str) {
		self.give(token, number);
		self.state().elsewhere.push(token.into());
	}

	/// The text of each message sent from `number`.
	pub fn sent(&self, number: &str) -> Vec<String> {
		self.state()
			.sent
			.iter()
			.filter(|(from, _)| from == number)
			.map(|(_, text)| text.clone())
			.collect()
	}

	/// Answer the next message `status`, sending it all the same where it
	/// `is_sent`.
	pub fn fail_next(&self, status: StatusCode, is_sent: bool) {
		self.state().next = Some((status, is_sent));
	}

	/// Answer nobody sending from `number` until this is called with another,
	/// though what they send is sent.
	pub fn hold(&self, number: Option<&str>) {
		self.state().held = number.map(SmolStr::from);
	}

	/// Tell the application at `callback` of `messages`, each the number it
	/// came to, its id and its text, answering what the application did.
	pub async fn tell(
		callback: &str,
		messages: &[(&str, &str, &str)],
	) -> StatusCode {
		let body = MediaType::Json.serialize(&Self::body(messages)).unwrap();
		let signature = CallbackTestGate::sign(&body);
		Self::post(callback, body, &signature).await
	}

	/// Post `body` to the application at `callback` signed `signature`.
	pub async fn post(
		callback: &str,
		body: Vec<u8>,
		signature: &str,
	) -> StatusCode {
		Request::post(callback)
			.with_header_raw(CallbackTestGate::SIGNATURE, signature)
			.with_content_type(MediaType::Json)
			.with_body(body)
			.send()
			.await
			.unwrap()
			.status()
	}

	/// What the application is told of `messages`.
	pub fn body(messages: &[(&str, &str, &str)]) -> Value {
		let entries = messages
			.iter()
			.map(|(number, id, text)| {
				let (number, id, text) =
					(number.to_string(), id.to_string(), text.to_string());
				value!({
					"id": "an application",
					"changes": [{
						"field": "messages",
						"value": {
							"messaging_product": "whatsapp",
							"metadata": { "phone_number_id": number },
							"messages": [{
								"id": id,
								"from": "15550001111",
								"type": "text",
								"text": { "body": text },
							}],
						},
					}],
				})
			})
			.collect::<Vec<_>>();
		value!({
			"object": "whatsapp_business_account",
			"entry": (Value::List(entries)),
		})
	}

	fn state(&self) -> std::sync::MutexGuard<'_, MockVendorState> {
		self.state.lock().unwrap_or_else(|err| err.into_inner())
	}

	async fn answer(
		state: &std::sync::Mutex<MockVendorState>,
		request: Request,
	) -> Result<Response> {
		let state = || state.lock().unwrap_or_else(|err| err.into_inner());
		let token = request
			.headers()
			.first_raw("authorization")
			.and_then(|header| header.strip_prefix("Bearer "))
			.unwrap_or_default()
			.to_string();
		let numbers = state()
			.numbers
			.iter()
			.filter(|(held, _)| *held == token)
			.map(|(_, number)| number.clone())
			.collect::<Vec<_>>();
		if numbers.is_empty() {
			return Err(HttpError::from_status(StatusCode::UNAUTHORIZED).into());
		}
		let path = request.path().clone();
		let Some(number) = path
			.first()
			.filter(|_| path.len() == 2)
			.map(|number| SmolStr::from(number.as_str()))
		else {
			let application = match state().elsewhere.contains(&token) {
				true => "somebody else's",
				false => CallbackTestGate::APPLICATION,
			};
			let numbers = numbers.iter().map(|name| Value::str(name.as_str()));
			return Response::with_json(&value!({
				"app_id": application,
				"phone_numbers": (Value::List(numbers.collect())),
			}));
		};
		if !numbers.contains(&number) {
			return Err(HttpError::from_status(StatusCode::FORBIDDEN).into());
		}
		let body = request.into_parts().1.into_json::<Value>().await?;
		let text = body["text"].as_str().unwrap_or_default().to_string();
		let (next, count) = {
			let mut state = state();
			let next = state.next.take();
			if next.is_none_or(|(_, is_sent)| is_sent) {
				state.sent.push((number.clone(), text));
			}
			(next, state.sent.len() as u64)
		};
		while state().held.as_ref() == Some(&number) {
			time_ext::sleep_millis(10).await;
		}
		match next {
			Some((status, _)) => Response::from_status(status).xok(),
			None => Response::with_json(&value!({
				"messages": [{ "id": count }]
			})),
		}
	}
}
