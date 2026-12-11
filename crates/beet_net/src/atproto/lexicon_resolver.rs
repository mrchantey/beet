//! Resolving a lexicon by its NSID, as any stranger reading a record does.
use crate::prelude::*;
use beet_core::prelude::*;

/// Resolves an NSID to its lexicon, the walk the protocol specifies: the
/// authority's `_lexicon` TXT record ([`Nsid::lexicon_record`]) names an
/// account, whose public repo holds the lexicon as a
/// `com.atproto.lexicon.schema` record keyed by the NSID without its
/// fragment. It never walks up to a parent domain, so `org.beet.space.package`
/// resolves through `_lexicon.space.beet.org` and never `_lexicon.beet.org`.
#[derive(Debug, Default, Clone)]
pub struct LexiconResolver {
	/// Where the `_lexicon` records are looked up.
	dns: DohResolver,
	/// Where the account's PDS is found.
	dids: DidResolver,
}

impl LexiconResolver {
	/// The account `nsid`'s authority names.
	///
	/// # Errors
	/// Errors naming the record when no account is named there.
	pub async fn account(&self, nsid: &Nsid) -> Result<Did> {
		let record = nsid.lexicon_record();
		self.dns.did_record(&record).await?.ok_or_else(|| {
			bevyhow!(
				"`{nsid}` does not resolve: `{record}` holds no `did=` TXT \
				 record"
			)
		})
	}

	/// The lexicon `nsid` names and the account publishing it.
	///
	/// # Errors
	/// Errors when the authority names no account, its public repo holds no
	/// such lexicon, or the one it holds names another id.
	pub async fn resolve(&self, nsid: &Nsid) -> Result<(Did, LexiconDoc)> {
		let (did, entry) = self.resolve_entry(nsid).await?;
		(did, entry.value).xok()
	}

	/// The lexicon record `nsid` names, with the cid it was read at, and the
	/// account publishing it.
	///
	/// # Errors
	/// Errors as [`resolve`](Self::resolve) does.
	pub async fn resolve_entry(
		&self,
		nsid: &Nsid,
	) -> Result<(Did, RecordEntry<LexiconDoc>)> {
		let did = self.account(nsid).await?;
		let id = nsid.as_str().split('#').next().unwrap_or_default();
		let pds = Pds::new(
			XrpcPds::new(did.clone()).with_resolver(self.dids.clone()),
		);
		let entry = pds
			.get::<LexiconDoc>(&Rkey::parse(id)?)
			.await?
			.ok_or_else(|| {
				bevyhow!(
					"`{nsid}` does not resolve: {did}'s public repo holds no \
					 `{}` record `{id}`",
					LexiconDoc::COLLECTION
				)
			})?;
		if entry.value.id.as_str() != id {
			bevybail!(
				"`{nsid}` does not resolve: {did}'s record `{id}` declares the \
				 lexicon `{}`",
				entry.value.id
			);
		}
		(did, entry).xok()
	}
}
