use beet_core::prelude::*;

/// Scopes by a server's own names, printed as a request writes them, one space
/// between.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let granted = ScopeSet::parse("read:cards write:cards");
/// let needed = ScopeSet::from_iter(["read:cards", "read:boards"]);
/// needed.missing_from(&granted).to_string().xpect_eq("read:boards");
/// ```
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Serialize,
	Deserialize,
)]
#[serde(transparent)]
pub struct ScopeSet(BTreeSet<SmolStr>);

impl ScopeSet {
	/// The scopes `text` lists, separated by spaces or commas, servers
	/// answering either.
	pub fn parse(text: &str) -> Self {
		text.split(|ch: char| ch.is_whitespace() || ch == ',')
			.filter(|scope| !scope.is_empty())
			.collect()
	}

	/// Whether there are none.
	pub fn is_empty(&self) -> bool { self.0.is_empty() }

	/// How many there are.
	pub fn len(&self) -> usize { self.0.len() }

	/// Every scope, in order.
	pub fn iter(&self) -> impl Iterator<Item = &SmolStr> { self.0.iter() }

	/// Whether `scope` is one.
	pub fn contains(&self, scope: &str) -> bool { self.0.contains(scope) }

	/// Whether every scope of `other` is one.
	pub fn covers(&self, other: &Self) -> bool { other.0.is_subset(&self.0) }

	/// The scopes here that `granted` lacks.
	pub fn missing_from(&self, granted: &Self) -> Self {
		self.0.difference(&granted.0).cloned().collect()
	}

	/// Every scope as one text, `separator` between, for a server that reads
	/// no spaces.
	pub fn join(&self, separator: &str) -> String {
		self.0
			.iter()
			.map(SmolStr::as_str)
			.collect::<Vec<_>>()
			.join(separator)
	}

	/// The scopes of both.
	pub fn union(&self, other: &Self) -> Self {
		self.0.union(&other.0).cloned().collect()
	}
}

impl core::fmt::Display for ScopeSet {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(&self.join(" "))
	}
}

impl<T: Into<SmolStr>> FromIterator<T> for ScopeSet {
	fn from_iter<I: IntoIterator<Item = T>>(scopes: I) -> Self {
		Self(scopes.into_iter().map(Into::into).collect())
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Either separator reads, and one set is weighed against another.
	#[beet_core::test]
	fn reads_and_compares() {
		let granted = ScopeSet::parse("write,read  read");
		granted.to_string().xpect_eq("read write");
		granted.join(",").xpect_eq("read,write");
		granted.covers(&ScopeSet::parse("read")).xpect_true();
		granted.covers(&ScopeSet::parse("read admin")).xpect_false();
		granted.union(&ScopeSet::parse("admin")).len().xpect_eq(3);
		ScopeSet::parse("").is_empty().xpect_true();
	}
}
