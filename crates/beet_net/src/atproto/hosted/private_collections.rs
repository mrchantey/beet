//! [`PrivateCollections`]: what a public repo never takes.
use crate::prelude::*;
use beet_core::prelude::*;

/// The collections a host keeps out of every public repo, each an nsid or
/// everything beneath one (`com.example.home.*`): records whose authors mean
/// them for spaces alone, so a program writing one to the wrong repo is
/// refused rather than showing it to the network, which forgets nothing.
///
/// One an account arrives with is not refused: whatever its last host showed
/// is shown already.
#[derive(Debug, Clone, Default, PartialEq, Eq, Reflect, Deref)]
#[reflect(Default)]
pub struct PrivateCollections(pub Vec<SmolStr>);

impl PrivateCollections {
	/// Whether `collection` is one.
	pub fn holds(&self, collection: &Nsid) -> bool {
		let collection = collection.as_str();
		self.iter().any(|named| match named.strip_suffix(".*") {
			Some(authority) => collection
				.strip_prefix(authority)
				.is_some_and(|rest| rest.starts_with('.')),
			None => named == collection,
		})
	}

	/// Refuse a record of `collection` in a public repo where it is one.
	pub(super) fn check(&self, collection: &Nsid) -> Result {
		if self.holds(collection) {
			return Err(PdsRefusal::invalid(format!(
				"`{collection}` is private, so it is kept in a space \
				 (`com.atproto.space.putRecord`) and never in a public repo"
			))
			.into());
		}
		OK
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A name holds itself, and one ending `.*` what is beneath it alone;
	/// the public repo refuses either by every verb that writes one, a
	/// space takes both, and one there already may still go.
	#[beet_core::test]
	async fn stays_out_of_the_public_repo() {
		let plain = HostedPds::temp().await.unwrap();
		let private = PrivateCollections(vec![
			"com.example.home.*".into(),
			"com.example.diary".into(),
		]);
		for (name, held) in [
			("com.example.diary", true),
			("com.example.home.light", true),
			("com.example.home", false),
			("com.example.homes", false),
			("com.example.diary.entry", false),
		] {
			private.holds(&Nsid::parse(name).unwrap()).xpect_eq(held);
		}
		let diary = nsid!("com.example.diary");
		let entry = || {
			Rkeyed::new(
				Rkey::parse("a").unwrap(),
				AtprotoValue::try_from(value!({ "text": "dear diary" }))
					.unwrap(),
			)
		};
		Pds::new(plain.clone())
			.put_record(&diary, entry())
			.await
			.unwrap();
		let pds = Pds::new(plain.with_private(private));
		pds.put_record(&diary, entry())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`com.example.diary` is private");
		pds.delete_record(&diary, &Rkey::parse("a").unwrap())
			.await
			.unwrap();
		let space = pds.package_space("diary").unwrap();
		space.create_space().await.unwrap();
		space.put_record(&diary, entry()).await.unwrap();
	}
}
