//! [`ThinWebRuntime`]: the script serving a page that needs no world.
use super::PageTable;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::platform::sync::LazyLock;

/// The script a package ships as its
/// [`ThinWebRuntime`](beet_core::prelude::Platform::ThinWebRuntime), written by
/// hand and held by the binary that builds it.
///
/// ```bsx
/// <Package name="todos" version="0.1.0">
/// 	<Runtime name="beet-ui" platform="browser" features=["web_ui"]/>
/// 	<Runtime name="beet-thin" platform="thin-web"/>
/// </Package>
/// ```
///
/// It is two halves over one [`PageTable`]. The [head](Self::head) is in the
/// page itself, after its table: it shows what the [`PaintReplica`] holds of
/// the user's records before anything paints. The [body](Self::body) is the
/// runtime's own file, the same for every page: it shows what their store
/// holds, corrects the replica by it, follows what other tabs write
/// ([`RecordsChannel`]), and answers a click with the page's own scripts. Either
/// leaves a page that is not as its table says to a full runtime.
///
/// ## A click
///
/// Each script a click reaches runs in the page's [`ScriptSandbox`], one click
/// at a time, reading and writing the records the table gives it. Its writes are
/// held until every script of that click has answered, then stored in the one
/// transaction they are read again in, so two tabs lose nothing of each other's
/// and a click is stored whole or not at all. A call only a full runtime answers
/// ends the run with nothing stored, and boots one with the click still queued
/// ([`PreBoot`]).
///
/// Each file is written against the names Rust gives it here, so no address,
/// collection or bound is spelled twice, and `value.js` and `write.js` are held
/// to what a full runtime does by the cases in `conformance/`.
pub struct ThinWebRuntime;

impl ThinWebRuntime {
	/// The runtime's one file ([`Platform::JS`]), a module.
	pub fn body() -> &'static str {
		static BODY: LazyLock<String> = LazyLock::new(|| {
			[
				ThinWebRuntime::names(&[
					("GLOBAL", PreBoot::GLOBAL),
					("RECORDS", RecordsChannel::NAME),
					("WRITTEN", WebChannel::WRITTEN),
					("UPSTREAM", UpstreamRecord::COLLECTION.as_str()),
					("BLOBS", IndexedDbProtocol::OBJECT_STORE),
					("HOME", HomeTableStore::DEVICE_DB),
					("SANDBOX", ScriptSandbox::SANDBOX),
					("READY", ScriptSandbox::READY),
				]),
				ThinWebRuntime::value_names(),
				format!(
					"const CONTRACT={},REPLICA_BYTES={},GRACE={};\n{}",
					PageTable::CONTRACT,
					PaintReplica::MAX_BYTES,
					ScriptSandbox::GRACE.as_millis(),
					JsonTableStore::script(),
				),
				js_ext::compact(&IndexedDbProtocol::script()),
				js_ext::compact(include_str!("write.js")),
				js_ext::compact(include_str!("run.js")),
				js_ext::compact(include_str!("body.js")),
			]
			.join("\n")
		});
		&BODY
	}

	/// The classic script of a page's head, after its [`PageTable`] and the
	/// [`PreBoot`] script.
	pub fn head() -> &'static str {
		static HEAD: LazyLock<String> = LazyLock::new(|| {
			format!(
				"(()=>{{{}\n{}\n{}\n{}\n{}}})()",
				ThinWebRuntime::names(&[
					("GLOBAL", PreBoot::GLOBAL),
					("TABLE", PageTable::SCRIPT_TYPE),
					("HOME", HomeTableStore::DEVICE_DB),
				]),
				ThinWebRuntime::value_names(),
				PaintReplica::script(),
				js_ext::compact(include_str!("value.js")),
				js_ext::compact(include_str!("head.js")),
			)
		});
		&HEAD
	}

	/// What `value.js` and what is written over it read.
	fn value_names() -> String {
		Self::names(&[
			("FLOAT", AtprotoValue::FLOAT.as_str()),
			("PATCHES", PatchRecord::COLLECTION.as_str()),
			("SELF", Rkey::SELF.as_str()),
		])
	}

	/// Each name declared with its text.
	fn names(names: &[(&str, &str)]) -> String {
		names
			.iter()
			.map(|(name, text)| format!("{name}={text:?}"))
			.collect::<Vec<_>>()
			.join(",")
			.xmap(|names| format!("const {names};"))
	}
}

/// What a full runtime and `value.js` and `write.js` do with one case, in the
/// embedded engine, so no browser is needed to hold the two alike.
#[cfg(all(test, feature = "quickjs", not(target_arch = "wasm32")))]
mod test {
	use super::*;
	use beet_scene::prelude::*;

	/// The length of `text`, and compressed as a server sends it.
	fn weigh(text: &str) -> (usize, usize) {
		let mut sent = Vec::new();
		brotli::BrotliCompress(&mut text.as_bytes(), &mut sent, &default())
			.unwrap();
		(text.len(), sent.len())
	}

	/// A page of prose is no heavier than it was with a script of its own for
	/// its color scheme and the few bytes that keep a script out of its links,
	/// and the runtime no heavier than what it does is worth.
	#[beet_core::test]
	fn keeps_its_budget() {
		// a loader as a page carries it, its runtime's files named by content
		let [glue, module] = [b"glue", b"wasm"].map(|bytes| Cid::raw(bytes));
		let loader = format!(
			"const mod = await import(\"/runtime/beet-ui/browser/main.js?build={glue}\");\n\
			 await mod.default({{ module_or_path: fetch(\"/runtime/beet-ui/browser/main.wasm?build={module}\", {{ integrity: {:?} }}) }});\n\
			 await mod.start?.();",
			module.integrity().unwrap()
		);
		let weigh_head = |shortcuts: bool| {
			PreBoot::script(BootPolicy::Never, Some(&loader), true, shortcuts)
				.xmap(|script| weigh(&(script + ThinWebRuntime::head())))
		};
		let (raw, sent) = weigh_head(false);
		raw.xpect_less_than(6073);
		sent.xpect_less_than(2077);
		// what a page claiming a key carries besides
		let (keyed_raw, keyed_sent) = weigh_head(true);
		(keyed_raw - raw).xpect_less_than(1025);
		(keyed_sent - sent).xpect_less_than(513);
		let (raw, sent) = weigh(ThinWebRuntime::body());
		raw.xpect_less_than(12289);
		sent.xpect_less_than(4098);
	}

	/// What each case of `text` is answered with, by its name: `func` over what
	/// it was `given`, run as the runtime runs it, beside what is expected.
	/// `value` is absent for nothing, and `escalates` stands in for it where the
	/// case is a full runtime's.
	async fn thin(text: &str, func: &str) -> (Value, Value) {
		let mut cases = Value::parse_json(text).unwrap();
		let Value::List(items) = &mut cases else {
			panic!("the cases are a list");
		};
		let mut expected = Vec::new();
		for case in items.iter() {
			let mut answer =
				value!({ "name": (case.get("name").unwrap().clone()) });
			for (from, name) in
				[("expect", "value"), ("escalates", "escalates")]
			{
				if let (Some(expect), Ok(answer)) =
					(case.get(from), answer.as_map_mut())
				{
					answer.insert(name, expect.clone());
				}
			}
			expected.push(answer);
		}
		let script = Script::<Value, Value>::new(format!(
			"(() => {{ {}\n{}\n{}\nconst func = {func};\n\
			 return input.map(({{ name, given }}) => {{\n\
			 try {{ return {{ name, value: func(given) }}; }}\n\
			 catch (err) {{\n\
			 if (err !== ESCALATE) throw err;\n\
			 return {{ name, escalates: true }};\n\
			 }} }}); }})()",
			ThinWebRuntime::value_names(),
			ThinWebRuntime::names(&[(
				"UPSTREAM",
				UpstreamRecord::COLLECTION.as_str()
			)]),
			[include_str!("value.js"), include_str!("write.js")]
				.map(js_ext::compact)
				.join("\n"),
		));
		let answers = AsyncPlugin::world()
			.run_async_local_then(move |world| async move {
				script.run(cases, world, &ScriptConfig::default()).await
			})
			.await
			.unwrap();
		(answers, Value::List(expected))
	}

	/// Hold `func` and `full` both to the cases of `text`.
	async fn conform(
		text: &str,
		func: &str,
		full: impl Fn(&Value) -> Option<Value>,
	) {
		let (answers, expected) = thin(text, func).await;
		answers.xpect_eq(expected);
		for case in Value::parse_json(text).unwrap().as_list().unwrap() {
			let answer = full(case.get("given").unwrap());
			(case.get("name").unwrap(), answer.as_ref())
				.xpect_eq((case.get("name").unwrap(), case.get("expect")));
		}
	}

	/// The `name` a case was given, as a runtime holds it.
	fn given(case: &Value, name: &str) -> Value {
		AtprotoValue::from_wire(case.get(name).unwrap().clone())
			.unwrap()
			.decode()
	}

	/// `value` in its wire form, as the cases are written.
	fn wire(value: Value) -> Value {
		AtprotoValue::try_from(value).unwrap().into_wire()
	}

	#[beet_core::test]
	async fn shows_what_a_full_runtime_does() {
		conform(include_str!("conformance/shown.json"), "shown", |value| {
			AtprotoValue::from_wire(value.clone())
				.unwrap()
				.decode()
				.to_string()
				.xinto::<Value>()
				.xsome()
		})
		.await;
	}

	#[beet_core::test]
	async fn reads_what_a_full_runtime_does() {
		conform(
			include_str!("conformance/path.json"),
			"({ value, path }) => read(value, path)",
			|case| {
				let path = given(case, "path").to_string();
				given(case, "value")
					.get_path(&FieldPath::parse(&path).into_inner())
					.cloned()
					.map(wire)
			},
		)
		.await;
	}

	#[beet_core::test]
	async fn merges_as_a_full_runtime_does() {
		conform(
			include_str!("conformance/merge.json"),
			"({ under, over }) => merge(under, over)",
			|case| {
				given(case, "under")
					.xtap(|under| under.merge(given(case, "over")))
					.xmap(wire)
					.xsome()
			},
		)
		.await;
	}

	#[beet_core::test]
	async fn stores_the_difference_a_full_runtime_does() {
		conform(
			include_str!("conformance/difference.json"),
			"({ value, base }) => difference(value, base)",
			|case| given(case, "value").diff(&given(case, "base")).map(wire),
		)
		.await;
	}

	/// A run's writes leave the file a full runtime's own leave, every byte of
	/// it, and touch no row but their own.
	#[beet_core::test]
	async fn writes_the_file_a_full_runtime_does() {
		let text = include_str!("conformance/write.json");
		let (answers, expected) = thin(
			text,
			"({ file, upstream, written, changes }) =>
				commit(file ?? undefined, upstream, written, changes)",
		)
		.await;
		answers.xpect_eq(expected);
		for case in Value::parse_json(text).unwrap().as_list().unwrap() {
			if case.get("escalates").is_some() {
				continue;
			}
			let given = case.get("given").unwrap();
			(case.get("name").unwrap(), full_write(given).await.as_ref())
				.xpect_eq((case.get("name").unwrap(), case.get("expect")));
		}
	}

	/// A page reads the file a full runtime keeps an account's records in.
	#[beet_core::test]
	async fn names_the_file_a_full_runtime_does() {
		let ids = ["did:plc:abc/notes~1f", "did:web:localhost~3A8337/Todo~2B"]
			.map(|id| PartitionId::parse(id).unwrap());
		let script = Script::<Value, Value>::new(format!(
			"(() => {{ {}\nreturn input.map(fileOf); }})()",
			JsonTableStore::script()
		));
		let input = core::iter::once(String::new())
			.chain(ids.iter().map(PartitionId::file_path))
			.map(Value::str)
			.collect();
		let names = AsyncPlugin::world()
			.run_async_local_then(move |world| async move {
				script
					.run(Value::List(input), world, &ScriptConfig::default())
					.await
			})
			.await
			.unwrap();
		let expected = core::iter::once(JsonTableStore::file_name(None))
			.chain(ids.iter().map(|id| JsonTableStore::file_name(Some(id))))
			.map(Value::str)
			.collect();
		names.xpect_eq(Value::List(expected));
	}

	/// The file a full runtime leaves making the changes of `given`, its clock
	/// read as the case's.
	async fn full_write(given: &Value) -> Option<Value> {
		let field = |name: &str| given.get(name).unwrap().clone();
		let file = FwdPath::new(JsonTableStore::file_name(None)).unwrap();
		let blobs = BlobStore::new(InMemoryBlobStore::new());
		if let Value::Str(text) = field("file") {
			blobs.insert(&file, text.to_string()).await.unwrap();
		}
		let upstream = AtprotoValue::from_wire(field("upstream"))
			.unwrap()
			.into_serde::<UpstreamRecord>()
			.unwrap();
		let records =
			Records::user(JsonTableStore::over(blobs.clone()).unwrap())
				.with_upstream(upstream);
		let started = Timestamp::now();
		for change in field("changes").as_list().unwrap() {
			let [subject, writes] = change.as_list().unwrap().as_slice() else {
				panic!("a change is a subject and its writes");
			};
			let target = subject.get("target").unwrap().to_string();
			let default = AtprotoValue::from_wire(
				subject.get("default").unwrap().clone(),
			)
			.unwrap()
			.decode();
			let writes = writes
				.as_list()
				.unwrap()
				.iter()
				.map(|write| {
					let write = write.as_list().unwrap();
					let path = FieldPath::parse(write[0].as_str().unwrap());
					(path.into_inner(), write.get(1).cloned())
				})
				.collect::<Vec<_>>();
			match RecordId::parse(&target) {
				Ok(id) => write_record(&records, &id, &default, writes).await,
				// what a user sets of a component, as `UserFields` does
				Err(_) => write_component(&records, &target, writes).await,
			}
		}
		let bytes = blobs.get(&file).await.ok()?;
		let text = String::from_utf8(bytes.to_vec()).unwrap();
		// the one thing a case cannot give it: when it was written
		let written = field("written").to_string();
		text.lines()
			.map(|line| {
				let stamp = line
					.trim()
					.strip_prefix("\"written\": \"")
					.and_then(|line| line.strip_suffix('"'));
				match stamp.map(|stamp| {
					(stamp, Timestamp::parse_rfc3339(stamp).unwrap())
				}) {
					Some((stamp, time)) if time >= started => {
						line.replace(stamp, &written)
					}
					_ => line.to_string(),
				}
			})
			.map(|line| line + "\n")
			.collect::<String>()
			.xinto::<Value>()
			.xsome()
	}

	/// Make `writes` to a record as its entity does, one with no value unset.
	async fn write_record(
		records: &Records,
		id: &RecordId,
		default: &Value,
		writes: Vec<(Vec<FieldSegment>, Option<Value>)>,
	) {
		for (path, to) in writes {
			let stored = records.stored(id).await.unwrap();
			let mut value = default.clone();
			if let Some(set) = stored.clone() {
				value.merge(set);
			}
			match to {
				Some(to) => value.set_path(&path, to).unwrap(),
				None => value.unset_field(&path, Some(default)).unwrap(),
			}
			match value.diff(default) {
				set if set == stored => {}
				Some(set) => records.put(id, set).await.unwrap(),
				None => records.remove(id).await.unwrap(),
			}
		}
	}


	/// Make `writes` to the fields a user sets of the component `target`
	/// addresses, as [`UserPlace`] does.
	async fn write_component(
		records: &Records,
		target: &str,
		writes: Vec<(Vec<FieldSegment>, Option<Value>)>,
	) {
		let target = SceneAddress::parse(target, AddressRoot::Scene).unwrap();
		for (path, to) in writes {
			let op = match to {
				Some(to) => UserFieldOp::Set(to),
				None => UserFieldOp::Unset,
			};
			let mut fields = Value::Map(UserFields::of_patch(
				records.patch_at(&target).await.unwrap(),
			));
			op.apply(&mut fields, &FieldPath::new(path)).unwrap();
			match UserFields::patch(&target, fields.into_map().unwrap()) {
				Some(patch) => records.put_patch(patch).await.unwrap(),
				None => records.remove_patch(&target).await.unwrap(),
			}
		}
	}

	/// JavaScript holds what Rust says it does, which decides what a page shows
	/// with no world.
	#[beet_core::test]
	async fn holds_what_a_full_runtime_says_it_does() {
		conform(
			include_str!("conformance/portable.json"),
			"isPortable",
			|value| {
				AtprotoValue::from_wire(value.clone())
					.unwrap()
					.decode()
					.xmap(|value| PaintReplica::is_portable(&value))
					.xmap(Value::Bool)
					.xsome()
			},
		)
		.await;
	}

	/// An address is a script where a full runtime says it is, so neither
	/// writes one into a page.
	#[beet_core::test]
	async fn tells_a_script_a_full_runtime_does() {
		conform(
			include_str!("conformance/script.json"),
			"isScript",
			|text| {
				html_ext::is_script_address(text.as_str().unwrap())
					.xmap(Value::Bool)
					.xsome()
			},
		)
		.await;
	}

	/// A key pressed names a shortcut before any world as it does in one.
	#[beet_core::test]
	async fn answers_the_keys_a_full_runtime_does() {
		conform(
			include_str!("conformance/keys.json"),
			&format!(
				"({{ shortcuts, key, held }}) => {{\n\
				 let clicked = false;\n\
				 const extras = {{}}, SHORTCUTS = '', OWNS_KEYS = '';\n\
				 const document = {{ querySelectorAll: () => [{{\n\
				 getAttribute: () => shortcuts,\n\
				 click: () => {{ clicked = true; }},\n\
				 }}] }};\n\
				 {}\n\
				 extras.keydown({{\n\
				 key, target: {{}}, preventDefault() {{}},\n\
				 getModifierState: (name) => held.includes(name),\n\
				 }});\n\
				 return clicked;\n\
				 }}",
				js_ext::compact(include_str!("../pre_boot_keys.js"))
			),
			|case| {
				let held = case.get("held").unwrap();
				let held = held
					.as_list()
					.unwrap()
					.iter()
					.map(|name| name.as_str().unwrap())
					.collect::<Vec<_>>();
				KeyShortcuts::names(
					given(case, "shortcuts").as_str().unwrap(),
					given(case, "key").as_str().unwrap(),
					&held,
				)
				.xmap(Value::Bool)
				.xsome()
			},
		)
		.await;
	}
}
