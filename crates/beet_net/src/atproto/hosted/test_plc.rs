//! [`TestPlc`]: a did directory of a test's own.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::Ordering;
use std::sync::Mutex;

/// A did directory on a local port, over memory, checking what it is sent as
/// <https://plc.directory> does.
#[derive(Clone)]
pub struct TestPlc {
	/// Its address.
	pub url: String,
	operations: Arc<Mutex<HashMap<Did, Vec<PlcOperation>>>>,
	loses: Arc<AtomicBool>,
}

impl TestPlc {
	/// A directory knowing no one.
	pub async fn spawn() -> Self {
		let operations =
			Arc::new(Mutex::new(HashMap::<Did, Vec<PlcOperation>>::default()));
		let held = operations.clone();
		let loses = Arc::new(AtomicBool::default());
		let losing = loses.clone();
		let url = HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let (held, losing) = (held.clone(), losing.clone());
				async move {
					let is_write = request.method() == &HttpMethod::Post;
					let answer = Self::answer(&held, request).await;
					if is_write && losing.swap(false, Ordering::SeqCst) {
						return Response::from_status(
							StatusCode::GATEWAY_TIMEOUT,
						);
					}
					answer
						.unwrap_or_else(|err| {
							Response::from_status(StatusCode::BAD_REQUEST)
								.with_body(err.to_string())
						})
						// a page resolves a did as any program does
						.with_header("access-control-allow-origin", "*")
				}
			},
		))
		.await;
		Self {
			url,
			operations,
			loses,
		}
	}

	/// Take the next operation, and lose the answer to it.
	pub fn lose_answer(&self) { self.loses.store(true, Ordering::SeqCst); }

	/// Take `operation` as `did`'s latest, whether or not it follows.
	pub fn seed(&self, did: &Did, operation: PlcOperation) {
		self.operations
			.lock()
			.unwrap()
			.entry(did.clone())
			.or_default()
			.push(operation);
	}

	/// The latest operation of `did`.
	pub fn latest(&self, did: &Did) -> PlcOperation {
		self.operations.lock().unwrap()[did].last().unwrap().clone()
	}

	/// What resolves through it.
	pub fn resolver(&self) -> DidResolver {
		DidResolver {
			plc_directory: self.url.as_str().into(),
		}
	}

	async fn answer(
		held: &Mutex<HashMap<Did, Vec<PlcOperation>>>,
		request: Request,
	) -> Result<Response> {
		let path = request.url().path().clone();
		let did = Did::parse(path.first().map_or("", |did| did.as_str()))?;
		if request.method() == &HttpMethod::Post {
			let next = request.deserialize::<PlcOperation>().await?;
			let mut held = held.lock().unwrap();
			match held.get(&did).and_then(|log| log.last()) {
				Some(last) => {
					next.verify(&last.rotation_keys)?;
					if next.prev.as_ref() != Some(&last.cid()?) {
						bevybail!("the operation does not follow the last");
					}
				}
				None => {
					next.verify(&next.rotation_keys)?;
					if next.genesis_did()? != did {
						bevybail!("the operation begins another did");
					}
				}
			}
			held.entry(did).or_default().push(next);
			return Response::ok().xok();
		}
		let held = held.lock().unwrap();
		let Some(last) = held.get(&did).and_then(|log| log.last()) else {
			return Response::from_status(StatusCode::NOT_FOUND).xok();
		};
		match path.len() {
			1 => Response::with_json(&last.document(&did)?),
			_ => Response::with_json(last),
		}
	}
}
