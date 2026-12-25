//! [`TestPlc`]: a did directory of a test's own.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::Ordering;
use std::sync::Mutex;

type PlcLogs = Arc<Mutex<HashMap<Did, Vec<PlcEntry>>>>;

/// A did directory on a local port, over memory, checking what it is sent as
/// <https://plc.directory> does.
#[derive(Clone)]
pub struct TestPlc {
	/// Its address.
	pub url: String,
	operations: PlcLogs,
	/// Whether it answers nothing.
	is_down: Arc<AtomicBool>,
	/// Whether it takes the next operation and fails in answering.
	loses: Arc<AtomicBool>,
}

impl TestPlc {
	/// A directory knowing no one.
	pub async fn spawn() -> Self {
		let operations = PlcLogs::default();
		let held = operations.clone();
		let is_down = Arc::<AtomicBool>::default();
		let down = is_down.clone();
		let loses = Arc::<AtomicBool>::default();
		let losing = loses.clone();
		let url = HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let held = held.clone();
				let is_down = down.load(Ordering::Relaxed);
				let is_lost = request.method() == &HttpMethod::Post
					&& losing.swap(false, Ordering::Relaxed);
				async move {
					if is_down {
						return Response::from_status(
							StatusCode::SERVICE_UNAVAILABLE,
						);
					}
					let answer = Self::answer(&held, request).await;
					if is_lost {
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
			is_down,
			loses,
		}
	}

	/// Whether it answers nothing from now on.
	pub fn set_down(&self, is_down: bool) {
		self.is_down.store(is_down, Ordering::Relaxed);
	}

	/// Take the next operation, and lose the answer to it.
	pub fn lose_answer(&self) { self.loses.store(true, Ordering::Relaxed); }

	/// Take `operation` as `did`'s latest, whether or not it follows.
	pub fn seed(&self, did: &Did, operation: PlcOperation) {
		let entry = PlcEntry::new(
			Value::from_serde(&operation).unwrap(),
			Timestamp::now(),
		)
		.unwrap();
		self.operations
			.lock()
			.unwrap()
			.entry(did.clone())
			.or_default()
			.push(entry);
	}

	/// Have `signer` end `did`, as a host's key may.
	pub async fn end(&self, did: &Did, signer: &PlcSigner) {
		let mut end = value!({
			"type": (PlcOperation::TOMBSTONE),
			"prev": (self.latest(did).cid().unwrap().to_string()),
		});
		let message = PlcOperation::block_of(&end).unwrap();
		let sig = Es256Key::encode(&signer.sign(message).await.unwrap());
		end.insert("sig", sig).unwrap();
		PlcDirectory::new(&self.url).post(did, &end).await.unwrap();
	}

	/// The latest operation of `did`.
	pub fn latest(&self, did: &Did) -> PlcOperation {
		self.operations.lock().unwrap()[did]
			.last()
			.unwrap()
			.operation()
			.unwrap()
	}

	/// Everything `did`'s log holds as made `age` earlier than it was.
	pub fn age(&self, did: &Did, age: Duration) {
		for entry in self.operations.lock().unwrap().get_mut(did).unwrap() {
			entry.created = entry.created - age;
		}
	}

	/// Take `next` into `log`, following its last or, by a key stronger than
	/// what signed whatever came since, undoing that.
	fn follow(log: &mut Vec<PlcEntry>, next: Value) -> Result {
		let now = Timestamp::now();
		let prev = Cid::parse(next["prev"].as_str()?)?;
		let next = PlcEntry::new(next, now)?;
		let after = log
			.iter()
			.position(|entry| !entry.nullified && prev == entry.cid)
			.ok_or_else(|| {
				bevyhow!("the operation follows none that stands")
			})?;
		let keys = log[after].operation()?.rotation_keys;
		let signer = next.signer(&keys)?;
		let since = log[after + 1..]
			.iter()
			.position(|entry| !entry.nullified)
			.map(|index| after + 1 + index);
		if let Some(since) = since {
			if log[since].signer(&keys)? <= signer {
				bevybail!("a stronger key signed what this undoes");
			}
			if log[since].created + OwnKey::UNDO <= now {
				bevybail!("what this undoes is too old to be");
			}
			for entry in &mut log[since..] {
				entry.nullified = true;
			}
		}
		log.push(next);
		OK
	}

	/// What resolves through it.
	pub fn resolver(&self) -> DidResolver {
		DidResolver {
			plc_directory: self.url.as_str().into(),
		}
	}

	async fn answer(
		held: &Mutex<HashMap<Did, Vec<PlcEntry>>>,
		request: Request,
	) -> Result<Response> {
		let path = request.url().path().clone();
		let did = Did::parse(path.first().map_or("", |did| did.as_str()))?;
		if request.method() == &HttpMethod::Post {
			let next = request.deserialize::<Value>().await?;
			let mut held = held.lock().unwrap();
			match held.get_mut(&did) {
				Some(log) => Self::follow(log, next)?,
				None => {
					let first = PlcEntry::new(next, Timestamp::now())?;
					let genesis = first.operation()?;
					first.signer(&genesis.rotation_keys)?;
					if genesis.genesis_did()? != did {
						bevybail!("the operation begins another did");
					}
					held.insert(did, vec![first]);
				}
			}
			return Response::ok().xok();
		}
		let held = held.lock().unwrap();
		let Some(log) = held.get(&did) else {
			return Response::from_status(StatusCode::NOT_FOUND).xok();
		};
		if path.last().is_some_and(|step| step == "audit") {
			return Response::with_json(log);
		}
		let last = log
			.last()
			.ok_or_else(|| bevyhow!("a log holds something"))?;
		match path.len() {
			1 if last.is_tombstone() => {
				Response::from_status(StatusCode::GONE).xok()
			}
			1 => Response::with_json(&last.operation()?.document(&did)?),
			_ => Response::with_json(last.raw()),
		}
	}
}
