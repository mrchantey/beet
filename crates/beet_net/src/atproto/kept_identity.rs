//! An account's did document, kept while its host is where it says.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// The did document of `did`, resolved on first use and kept, so a handle
/// making many calls of an account looks it up once, and looks again when
/// the host it knew has let the account go ([`has_moved`](Self::has_moved)).
/// Clones share it.
#[derive(Debug, Clone)]
pub(crate) struct KeptIdentity {
	did: Did,
	resolver: DidResolver,
	document: Arc<RwLock<Option<DidDocument>>>,
}

impl KeptIdentity {
	/// The identity of `did`, looked up through `resolver`.
	pub fn new(did: Did, resolver: DidResolver) -> Self {
		Self {
			did,
			resolver,
			document: default(),
		}
	}

	/// The account.
	pub fn did(&self) -> &Did { &self.did }

	/// What resolves it.
	pub fn resolver(&self) -> &DidResolver { &self.resolver }

	/// The document kept, resolved where there is none.
	pub async fn document(&self) -> Result<DidDocument> {
		let kept = self
			.document
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.clone();
		match kept {
			Some(document) => document.xok(),
			None => self.refresh().await,
		}
	}

	/// The document resolved afresh, ie once a key of it no longer verifies.
	pub async fn refresh(&self) -> Result<DidDocument> {
		let document = self.resolver.resolve(&self.did).await?;
		*self
			.document
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner) =
			Some(document.clone());
		document.xok()
	}

	/// The PDS the account lives on.
	pub async fn host(&self) -> Result<SmolStr> {
		self.document().await?.pds_endpoint()
	}

	/// Whether `host` refused with `err` because the account has moved from
	/// it, found where it is now, so the call is worth making there.
	pub async fn has_moved(&self, host: &str, err: &BevyError) -> bool {
		XrpcError::is(err, "RepoDeactivated")
			&& self
				.refresh()
				.await
				.and_then(|document| document.pds_endpoint())
				.is_ok_and(|current| current != host)
	}
}
