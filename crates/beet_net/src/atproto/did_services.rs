//! [`DidServices`]: what a part of a url space answers as, and
//! [`ServeDidDocument`], the one document naming them all.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// The services one part of a url space answers as, ie a PDS its
/// `#atproto_pds` and a package's records its `#beet_records`, each found by
/// whoever calls it in the did document of its address. Every part declares
/// [`ServeDidDocument`] beside its own, and whichever answers names the
/// services of all.
#[derive(Clone, Component)]
#[require(ServeDidDocument, SharedRoute)]
pub struct DidServices(
	Arc<
		dyn Fn(
				AsyncEntity,
			) -> MaybeSendBoxedFuture<'static, Result<Option<ServedDid>>>
			+ Send
			+ Sync,
	>,
);

/// What one part of a url space is known as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServedDid {
	/// Its address's own did, ie `did:web:pds.example`.
	pub did: Did,
	/// The services it answers as there.
	pub services: Vec<DidService>,
}

impl ServedDid {
	/// Whatever answers at `url` as each of `services`, an id and a type.
	///
	/// ## Errors
	/// Errors where `url` names no host.
	pub fn new<'a>(
		url: &str,
		services: impl IntoIterator<Item = (&'a str, &'a str)>,
	) -> Result<Self> {
		let parsed = Url::parse(url)?;
		let host = parsed
			.authority()
			.ok_or_else(|| bevyhow!("`{url}` names no host"))?;
		let endpoint = SmolStr::from(format!("{}://{host}", parsed.scheme()));
		Self {
			did: Self::did_of(host)?,
			services: services
				.into_iter()
				.map(|(id, r#type)| DidService {
					id: format!("#{}", id.trim_start_matches('#')).into(),
					r#type: r#type.into(),
					service_endpoint: endpoint.clone(),
				})
				.collect(),
		}
		.xok()
	}

	/// The did of the address `host`, its port with it.
	fn did_of(host: &str) -> Result<Did> {
		Did::parse(&format!("did:web:{}", host.replace(':', "%3A")))
	}

	/// The document naming these, which any page may read.
	pub fn document(&self) -> Result<Response> {
		Response::with_json(&value!({
			"@context": ["https://www.w3.org/ns/did/v1"],
			"id": (self.did.as_str()),
			"service": (Value::from_serde(&self.services)?),
		}))?
		.with_header("access-control-allow-origin", "*")
		.xok()
	}

	/// What `parts` are known as together at `host`, or where none has that
	/// address the first's.
	fn at(host: Option<&str>, parts: Vec<Self>) -> Option<Self> {
		let asked = host.and_then(|host| Self::did_of(host).ok());
		let did = parts
			.iter()
			.map(|part| &part.did)
			.find(|did| Some(*did) == asked.as_ref())
			.or(parts.first().map(|part| &part.did))?
			.clone();
		let mut services = Vec::<DidService>::new();
		for service in parts
			.into_iter()
			.filter(|part| part.did == did)
			.flat_map(|part| part.services)
		{
			if !services.contains(&service) {
				services.push(service);
			}
		}
		Self { did, services }.xsome()
	}
}

impl DidServices {
	/// Where a did's own document is asked for.
	pub const PATH: &'static str = "/.well-known/did.json";

	/// The services `served` answers its route's entity with, `None` where it
	/// is yet to be known as anything.
	pub fn new<Fut>(
		served: impl 'static + Send + Sync + Fn(AsyncEntity) -> Fut,
	) -> Self
	where
		Fut: 'static + MaybeSend + Future<Output = Result<Option<ServedDid>>>,
	{
		Self(Arc::new(move |entity| Box::pin(served(entity))))
	}
}

/// The did document of the address asked, naming every service the url space
/// of this route answers as there ([`DidServices`]).
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(PathPartial = PathPartial::new(DidServices::PATH))]
pub async fn ServeDidDocument(cx: ActionContext<Request>) -> Result<Response> {
	let parts = cx
		.caller
		.with_state::<(
			Query<(Entity, &DidServices)>,
			Query<&ChildOf>,
			Query<&PathPartial>,
		), _>(|route, (parts, ancestors, paths)| {
			let space = |entity| {
				PathPattern::namespace_root(entity, &ancestors, &paths)
			};
			let here = space(route);
			parts
				.iter()
				.filter(|(entity, _)| space(*entity) == here)
				.map(|(entity, part)| (entity, part.clone()))
				.collect::<Vec<_>>()
		})
		.await?;
	let mut served = Vec::new();
	for (entity, part) in parts {
		served.extend(part.0(cx.caller.world().entity(entity)).await?);
	}
	let host = cx.headers().get::<header::Host>().and_then(Result::ok);
	match ServedDid::at(host.as_deref(), served) {
		Some(served) => served.document(),
		None => Err(HttpError::new(
			StatusCode::NOT_FOUND,
			"nothing here has an address of its own to be known by",
		)
		.into()),
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Everything at the address asked is named in one document, once.
	#[beet_core::test]
	fn names_every_service_at_one_address() {
		let part = |url: &str, id: &str| {
			ServedDid::new(url, [(id, "Example")]).unwrap()
		};
		let parts = || {
			vec![
				part("https://pds.example", "atproto_pds"),
				part("https://notes.example/", "#beet_records"),
				part("https://pds.example/", "beet_records"),
				part("https://pds.example", "atproto_pds"),
			]
		};
		let names = |host| {
			let served = ServedDid::at(host, parts()).unwrap();
			let ids = served
				.services
				.iter()
				.map(|service| service.id.as_str())
				.collect::<Vec<_>>()
				.join(" ");
			format!("{} {ids}", served.did)
		};
		let pds = "did:web:pds.example #atproto_pds #beet_records";
		names(Some("pds.example")).xpect_eq(pds);
		names(Some("notes.example"))
			.xpect_eq("did:web:notes.example #beet_records");
		// a handle's own address, or none
		names(Some("ada.pds.example")).xpect_eq(pds);
		names(None).xpect_eq(pds);
		ServedDid::at(None, default()).xpect_none();
	}
}
