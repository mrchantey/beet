//! Where each field of a structured text was written: [`WrittenFields`].
use crate::prelude::*;

/// Where each key and list item of a TOML or YAML text was written, by its path
/// from the top, so an error in one names its line. Empty for any other format,
/// and for a text its format refuses.
///
/// ## Example
/// ```rust
/// # use beet_core::prelude::*;
/// let written = WrittenFields::of("title: Hello\ntags:\n  - ecs", &MediaType::Yaml);
/// written.get(&FieldPath::parse("title")).xpect_eq(Some(0));
/// written.get(&FieldPath::parse("tags.[0]")).xpect_eq(Some(21));
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WrittenFields(BTreeMap<FieldPath, u32>);

impl WrittenFields {
	/// The fields of `text` in `media_type`.
	pub fn of(text: &str, media_type: &MediaType) -> Self {
		match media_type {
			#[cfg(feature = "toml")]
			MediaType::Toml => Self::of_toml(text),
			MediaType::Yaml => Self(
				super::yaml::Yaml::written(text)
					.into_iter()
					.map(|(path, offset)| (path, offset as u32))
					.collect(),
			),
			_ => default(),
		}
	}

	#[cfg(feature = "toml")]
	fn of_toml(text: &str) -> Self {
		let Ok(table) = toml::de::DeTable::parse(text) else {
			return default();
		};
		let mut fields = Self::default();
		fields.push_table(&FieldPath::default(), table.get_ref());
		fields
	}

	/// Every key of `table`, which is at `path`, and all it holds.
	#[cfg(feature = "toml")]
	fn push_table(&mut self, path: &FieldPath, table: &toml::de::DeTable) {
		for (key, value) in table.iter() {
			let path = path.with_pushed(key.get_ref().as_ref());
			self.0.insert(path.clone(), key.span().start as u32);
			self.push_value(&path, value.get_ref());
		}
	}

	/// All that the `value` at `path` holds.
	#[cfg(feature = "toml")]
	fn push_value(&mut self, path: &FieldPath, value: &toml::de::DeValue) {
		match value {
			toml::de::DeValue::Table(table) => self.push_table(path, table),
			toml::de::DeValue::Array(items) => {
				for (index, item) in items.iter().enumerate() {
					let path = path.with_pushed(index);
					self.0.insert(path.clone(), item.span().start as u32);
					self.push_value(&path, item.get_ref());
				}
			}
			_ => {}
		}
	}

	/// Whether nothing is known of where any field was written.
	pub fn is_empty(&self) -> bool { self.0.is_empty() }

	/// Count every field from `offset` further back, for a text that is part
	/// of another.
	pub fn shift(&mut self, offset: u32) {
		for field in self.0.values_mut() {
			*field += offset;
		}
	}

	/// Where the field at `path` was written, else the closest one holding it.
	pub fn get(&self, path: &FieldPath) -> Option<u32> {
		let mut path = path.clone();
		loop {
			if let Some(offset) = self.0.get(&path) {
				return Some(*offset);
			}
			path.pop()?;
		}
	}

	/// The fields beneath `path`, each by its path from there, `path` itself
	/// the whole.
	pub fn beneath(&self, path: &FieldPath) -> Self {
		self.0
			.iter()
			.filter_map(|(field, offset)| {
				field
					.strip_prefix(path.as_slice())
					.map(|rest| (FieldPath::from(rest), *offset))
			})
			.collect::<BTreeMap<_, _>>()
			.xmap(Self)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// The line of `text` the field at `path` is said to be on.
	fn line(text: &str, media_type: MediaType, path: &str) -> Option<usize> {
		WrittenFields::of(text, &media_type)
			.get(&FieldPath::parse(path))
			.map(|offset| text[..offset as usize].matches('\n').count() + 1)
	}

	#[cfg(feature = "toml")]
	#[crate::test]
	fn places_toml() {
		let text = "title = \"One\"\n\n[Issue]\nwaits = [\n  \"./a\",\n  \"./b\",\n]\n";
		let line = |path| line(text, MediaType::Toml, path);
		line("title").xpect_eq(Some(1));
		line("Issue").xpect_eq(Some(3));
		line("Issue.waits").xpect_eq(Some(4));
		line("Issue.waits.[1]").xpect_eq(Some(6));
		// what is not written is where it would be
		line("Issue.waits.[7]").xpect_eq(Some(4));
		line("Issue.outcome").xpect_eq(Some(3));
		line("missing").xpect_none();
	}

	#[crate::test]
	fn places_yaml() {
		let text = "# why\ntitle: One\n\nIssue:\n  outcome: done\n  waits:\n    - ./a\n    - ./b\ntags: [x, y]\n";
		let line = |path| line(text, MediaType::Yaml, path);
		line("title").xpect_eq(Some(2));
		line("Issue").xpect_eq(Some(4));
		line("Issue.outcome").xpect_eq(Some(5));
		line("Issue.waits").xpect_eq(Some(6));
		line("Issue.waits.[1]").xpect_eq(Some(8));
		line("tags.[1]").xpect_eq(Some(9));
	}
}
