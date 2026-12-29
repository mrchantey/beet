//! Measurement only: names given to a runtime to find what the next one costs,
//! each a type of three fields, written and read by its name.
//!
//! `cost_reflect` registers types that reflect, `cost_component` components
//! that do, `cost_dynamic` components held as values by [`DynamicComponents`].
//! Each holds 50, and 200 with `cost_200`. `cost_harness` alone holds none, the
//! base the others are read against, their fixed cost in it.
use beet::exports::bevy::reflect::TypeRegistry;
use beet::prelude::*;

/// Registers the names, then writes and reads each once by its name.
pub struct CostPlugin;

impl Plugin for CostPlugin {
	fn build(&self, app: &mut App) {
		app.add_systems(Startup, exercise);
		#[cfg(any(feature = "cost_reflect", feature = "cost_component"))]
		{
			first::register(app);
			#[cfg(feature = "cost_200")]
			more::register(app);
		}
	}
}

#[cfg(any(feature = "cost_reflect", feature = "cost_component"))]
macro_rules! declare {
	($module:ident: $($name:ident)*) => {
		mod $module {
			use beet::prelude::*;
			$(
				#[derive(Default, Reflect)]
				#[cfg_attr(feature = "cost_component", derive(Component))]
				#[cfg_attr(feature = "cost_component", reflect(Component, Default))]
				#[cfg_attr(not(feature = "cost_component"), reflect(Default))]
				pub struct $name {
					count: u32,
					text: String,
					ratio: Option<f32>,
				}
			)*
			pub fn register(app: &mut App) {
				$(app.register_type::<$name>();)*
			}
		}
	};
}

#[cfg(any(feature = "cost_reflect", feature = "cost_component"))]
declare!(first:
	Cost000 Cost001 Cost002 Cost003 Cost004 Cost005 Cost006 Cost007
	Cost008 Cost009 Cost010 Cost011 Cost012 Cost013 Cost014 Cost015
	Cost016 Cost017 Cost018 Cost019 Cost020 Cost021 Cost022 Cost023
	Cost024 Cost025 Cost026 Cost027 Cost028 Cost029 Cost030 Cost031
	Cost032 Cost033 Cost034 Cost035 Cost036 Cost037 Cost038 Cost039
	Cost040 Cost041 Cost042 Cost043 Cost044 Cost045 Cost046 Cost047
	Cost048 Cost049
);

#[cfg(all(
	feature = "cost_200",
	any(feature = "cost_reflect", feature = "cost_component")
))]
declare!(more:
	Cost050 Cost051 Cost052 Cost053 Cost054 Cost055 Cost056 Cost057
	Cost058 Cost059 Cost060 Cost061 Cost062 Cost063 Cost064 Cost065
	Cost066 Cost067 Cost068 Cost069 Cost070 Cost071 Cost072 Cost073
	Cost074 Cost075 Cost076 Cost077 Cost078 Cost079 Cost080 Cost081
	Cost082 Cost083 Cost084 Cost085 Cost086 Cost087 Cost088 Cost089
	Cost090 Cost091 Cost092 Cost093 Cost094 Cost095 Cost096 Cost097
	Cost098 Cost099 Cost100 Cost101 Cost102 Cost103 Cost104 Cost105
	Cost106 Cost107 Cost108 Cost109 Cost110 Cost111 Cost112 Cost113
	Cost114 Cost115 Cost116 Cost117 Cost118 Cost119 Cost120 Cost121
	Cost122 Cost123 Cost124 Cost125 Cost126 Cost127 Cost128 Cost129
	Cost130 Cost131 Cost132 Cost133 Cost134 Cost135 Cost136 Cost137
	Cost138 Cost139 Cost140 Cost141 Cost142 Cost143 Cost144 Cost145
	Cost146 Cost147 Cost148 Cost149 Cost150 Cost151 Cost152 Cost153
	Cost154 Cost155 Cost156 Cost157 Cost158 Cost159 Cost160 Cost161
	Cost162 Cost163 Cost164 Cost165 Cost166 Cost167 Cost168 Cost169
	Cost170 Cost171 Cost172 Cost173 Cost174 Cost175 Cost176 Cost177
	Cost178 Cost179 Cost180 Cost181 Cost182 Cost183 Cost184 Cost185
	Cost186 Cost187 Cost188 Cost189 Cost190 Cost191 Cost192 Cost193
	Cost194 Cost195 Cost196 Cost197 Cost198 Cost199
);

/// Each name a value component is declared under, its schema the same three
/// fields.
#[cfg(feature = "cost_dynamic")]
static DECLARED: &[&str] = &[
	"com.example.cost#Cost000",
	"com.example.cost#Cost001",
	"com.example.cost#Cost002",
	"com.example.cost#Cost003",
	"com.example.cost#Cost004",
	"com.example.cost#Cost005",
	"com.example.cost#Cost006",
	"com.example.cost#Cost007",
	"com.example.cost#Cost008",
	"com.example.cost#Cost009",
	"com.example.cost#Cost010",
	"com.example.cost#Cost011",
	"com.example.cost#Cost012",
	"com.example.cost#Cost013",
	"com.example.cost#Cost014",
	"com.example.cost#Cost015",
	"com.example.cost#Cost016",
	"com.example.cost#Cost017",
	"com.example.cost#Cost018",
	"com.example.cost#Cost019",
	"com.example.cost#Cost020",
	"com.example.cost#Cost021",
	"com.example.cost#Cost022",
	"com.example.cost#Cost023",
	"com.example.cost#Cost024",
	"com.example.cost#Cost025",
	"com.example.cost#Cost026",
	"com.example.cost#Cost027",
	"com.example.cost#Cost028",
	"com.example.cost#Cost029",
	"com.example.cost#Cost030",
	"com.example.cost#Cost031",
	"com.example.cost#Cost032",
	"com.example.cost#Cost033",
	"com.example.cost#Cost034",
	"com.example.cost#Cost035",
	"com.example.cost#Cost036",
	"com.example.cost#Cost037",
	"com.example.cost#Cost038",
	"com.example.cost#Cost039",
	"com.example.cost#Cost040",
	"com.example.cost#Cost041",
	"com.example.cost#Cost042",
	"com.example.cost#Cost043",
	"com.example.cost#Cost044",
	"com.example.cost#Cost045",
	"com.example.cost#Cost046",
	"com.example.cost#Cost047",
	"com.example.cost#Cost048",
	"com.example.cost#Cost049",
];

#[cfg(all(feature = "cost_dynamic", feature = "cost_200"))]
static DECLARED_MORE: &[&str] = &[
	"com.example.cost#Cost050",
	"com.example.cost#Cost051",
	"com.example.cost#Cost052",
	"com.example.cost#Cost053",
	"com.example.cost#Cost054",
	"com.example.cost#Cost055",
	"com.example.cost#Cost056",
	"com.example.cost#Cost057",
	"com.example.cost#Cost058",
	"com.example.cost#Cost059",
	"com.example.cost#Cost060",
	"com.example.cost#Cost061",
	"com.example.cost#Cost062",
	"com.example.cost#Cost063",
	"com.example.cost#Cost064",
	"com.example.cost#Cost065",
	"com.example.cost#Cost066",
	"com.example.cost#Cost067",
	"com.example.cost#Cost068",
	"com.example.cost#Cost069",
	"com.example.cost#Cost070",
	"com.example.cost#Cost071",
	"com.example.cost#Cost072",
	"com.example.cost#Cost073",
	"com.example.cost#Cost074",
	"com.example.cost#Cost075",
	"com.example.cost#Cost076",
	"com.example.cost#Cost077",
	"com.example.cost#Cost078",
	"com.example.cost#Cost079",
	"com.example.cost#Cost080",
	"com.example.cost#Cost081",
	"com.example.cost#Cost082",
	"com.example.cost#Cost083",
	"com.example.cost#Cost084",
	"com.example.cost#Cost085",
	"com.example.cost#Cost086",
	"com.example.cost#Cost087",
	"com.example.cost#Cost088",
	"com.example.cost#Cost089",
	"com.example.cost#Cost090",
	"com.example.cost#Cost091",
	"com.example.cost#Cost092",
	"com.example.cost#Cost093",
	"com.example.cost#Cost094",
	"com.example.cost#Cost095",
	"com.example.cost#Cost096",
	"com.example.cost#Cost097",
	"com.example.cost#Cost098",
	"com.example.cost#Cost099",
	"com.example.cost#Cost100",
	"com.example.cost#Cost101",
	"com.example.cost#Cost102",
	"com.example.cost#Cost103",
	"com.example.cost#Cost104",
	"com.example.cost#Cost105",
	"com.example.cost#Cost106",
	"com.example.cost#Cost107",
	"com.example.cost#Cost108",
	"com.example.cost#Cost109",
	"com.example.cost#Cost110",
	"com.example.cost#Cost111",
	"com.example.cost#Cost112",
	"com.example.cost#Cost113",
	"com.example.cost#Cost114",
	"com.example.cost#Cost115",
	"com.example.cost#Cost116",
	"com.example.cost#Cost117",
	"com.example.cost#Cost118",
	"com.example.cost#Cost119",
	"com.example.cost#Cost120",
	"com.example.cost#Cost121",
	"com.example.cost#Cost122",
	"com.example.cost#Cost123",
	"com.example.cost#Cost124",
	"com.example.cost#Cost125",
	"com.example.cost#Cost126",
	"com.example.cost#Cost127",
	"com.example.cost#Cost128",
	"com.example.cost#Cost129",
	"com.example.cost#Cost130",
	"com.example.cost#Cost131",
	"com.example.cost#Cost132",
	"com.example.cost#Cost133",
	"com.example.cost#Cost134",
	"com.example.cost#Cost135",
	"com.example.cost#Cost136",
	"com.example.cost#Cost137",
	"com.example.cost#Cost138",
	"com.example.cost#Cost139",
	"com.example.cost#Cost140",
	"com.example.cost#Cost141",
	"com.example.cost#Cost142",
	"com.example.cost#Cost143",
	"com.example.cost#Cost144",
	"com.example.cost#Cost145",
	"com.example.cost#Cost146",
	"com.example.cost#Cost147",
	"com.example.cost#Cost148",
	"com.example.cost#Cost149",
	"com.example.cost#Cost150",
	"com.example.cost#Cost151",
	"com.example.cost#Cost152",
	"com.example.cost#Cost153",
	"com.example.cost#Cost154",
	"com.example.cost#Cost155",
	"com.example.cost#Cost156",
	"com.example.cost#Cost157",
	"com.example.cost#Cost158",
	"com.example.cost#Cost159",
	"com.example.cost#Cost160",
	"com.example.cost#Cost161",
	"com.example.cost#Cost162",
	"com.example.cost#Cost163",
	"com.example.cost#Cost164",
	"com.example.cost#Cost165",
	"com.example.cost#Cost166",
	"com.example.cost#Cost167",
	"com.example.cost#Cost168",
	"com.example.cost#Cost169",
	"com.example.cost#Cost170",
	"com.example.cost#Cost171",
	"com.example.cost#Cost172",
	"com.example.cost#Cost173",
	"com.example.cost#Cost174",
	"com.example.cost#Cost175",
	"com.example.cost#Cost176",
	"com.example.cost#Cost177",
	"com.example.cost#Cost178",
	"com.example.cost#Cost179",
	"com.example.cost#Cost180",
	"com.example.cost#Cost181",
	"com.example.cost#Cost182",
	"com.example.cost#Cost183",
	"com.example.cost#Cost184",
	"com.example.cost#Cost185",
	"com.example.cost#Cost186",
	"com.example.cost#Cost187",
	"com.example.cost#Cost188",
	"com.example.cost#Cost189",
	"com.example.cost#Cost190",
	"com.example.cost#Cost191",
	"com.example.cost#Cost192",
	"com.example.cost#Cost193",
	"com.example.cost#Cost194",
	"com.example.cost#Cost195",
	"com.example.cost#Cost196",
	"com.example.cost#Cost197",
	"com.example.cost#Cost198",
	"com.example.cost#Cost199",
];

/// Write and read every name by it, and log what was read, so nothing of one
/// is dropped as unused.
fn exercise(world: &mut World) {
	let registry = world.resource::<AppTypeRegistry>().clone();
	let entity = world.spawn_empty().id();
	let (mut names, mut components, mut read) = (0usize, 0usize, 0u64);
	{
		let registry = registry.read();
		names += registry.iter().count();
		components += registry
			.iter()
			.filter(|registration| registration.contains::<ReflectComponent>())
			.count();
		read += reflected(world, entity, &registry);
	}
	#[cfg(feature = "cost_dynamic")]
	{
		read += held(world, entity, DECLARED);
		#[cfg(feature = "cost_200")]
		{
			read += held(world, entity, DECLARED_MORE);
		}
	}
	info!("cost: {names} names, {components} components, {read} read");
	#[cfg(feature = "cost_bench")]
	bench::run(world);
	#[cfg(feature = "cost_names")]
	for registration in registry.read().iter() {
		info!(
			"cost name: {} {}",
			registration.type_info().type_path(),
			registration.contains::<ReflectComponent>()
		);
	}
}

/// What each verb costs to run, timed over rounds of the same work, and the most
/// the heap held.
#[cfg(feature = "cost_bench")]
pub mod bench {
	use beet::exports::bevy::reflect::structs::DynamicStruct;
	use beet::prelude::*;

	/// A component of the three fields every measured name has.
	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default)]
	pub struct Timed {
		count: u32,
		text: String,
		ratio: Option<f32>,
	}

	const ROUNDS: usize = 15;

	/// Run `func` `count` times a round, logging the spread of a round.
	fn rounds(name: &str, count: usize, mut func: impl FnMut()) {
		let mut times = (0..ROUNDS)
			.map(|_| {
				let start = Instant::now();
				(0..count).for_each(|_| func());
				start.elapsed().as_micros() as u64
			})
			.collect::<Vec<_>>();
		times.sort_unstable();
		info!(
			"cost bench: {name} x{count} min {} median {} max {} us",
			times[0],
			times[ROUNDS / 2],
			times[ROUNDS - 1]
		);
	}

	/// Time each verb, on a world whose registry holds [`Timed`].
	pub fn run(world: &mut World) {
		let registry = world.resource::<AppTypeRegistry>().clone();
		registry.write().register::<Timed>();
		let mut scene = String::from("<Sequence>");
		for index in 0..100 {
			scene.push_str(&format!(
				r#"<div class="row"><Log message="row {index}"/></div>"#
			));
		}
		scene.push_str("</Sequence>");
		// the first load, which makes every archetype, then the settled ones
		for (name, count) in [("load", 1), ("load again", 2)] {
			rounds(name, count, || {
				let root = BsxParser::spawn_checked(world, &scene).unwrap();
				world.entity_mut(root).despawn();
				world.flush();
			});
		}
		let registry = registry.read();
		let component = registry
			.get_type_data::<ReflectComponent>(core::any::TypeId::of::<Timed>())
			.unwrap()
			.clone();
		let mut value = DynamicStruct::default();
		value.insert("count", 1u32);
		value.insert("text", String::from("a value"));
		let mut patch = DynamicStruct::default();
		patch.insert("count", 2u32);
		let mut entity = world.spawn_empty();
		rounds("insert and remove", 2_000, || {
			component.insert(&mut entity, &value, &registry);
			component.remove(&mut entity);
		});
		component.insert(&mut entity, &value, &registry);
		rounds("replace", 5_000, || {
			component.insert(&mut entity, &value, &registry);
		});
		rounds("edit a field", 20_000, || {
			component.apply(&mut entity, &patch);
		});
		let mut read = 0;
		rounds("read", 20_000, || {
			read += component.reflect(&entity).is_some() as usize;
		});
		rounds("contains", 20_000, || {
			read += component.contains(&entity) as usize;
		});
		entity.despawn();
		info!("cost bench: {read} read, heap peak {}", peak());
	}

	#[cfg(not(target_arch = "wasm32"))]
	fn peak() -> &'static str { "in the board's own health log" }

	#[cfg(target_arch = "wasm32")]
	use counted::peak;

	/// The heap, counted as it is asked for.
	#[cfg(target_arch = "wasm32")]
	mod counted {
		use core::alloc::GlobalAlloc;
		use core::alloc::Layout;
		use core::sync::atomic::AtomicUsize;
		use core::sync::atomic::Ordering::Relaxed;
		use std::alloc::System;

		struct Counted;
		#[global_allocator]
		static HEAP: Counted = Counted;
		static HELD: AtomicUsize = AtomicUsize::new(0);
		static PEAK: AtomicUsize = AtomicUsize::new(0);

		pub fn peak() -> usize { PEAK.load(Relaxed) }

		// SAFETY: each call is the system's own, counted beside it
		unsafe impl GlobalAlloc for Counted {
			unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
				let held =
					HELD.fetch_add(layout.size(), Relaxed) + layout.size();
				PEAK.fetch_max(held, Relaxed);
				unsafe { System.alloc(layout) }
			}
			unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
				HELD.fetch_sub(layout.size(), Relaxed);
				unsafe { System.dealloc(ptr, layout) }
			}
		}
	}
}

/// Each registered type of this module, written and read through reflection.
fn reflected(
	world: &mut World,
	entity: Entity,
	registry: &TypeRegistry,
) -> u64 {
	use beet::exports::bevy::reflect::structs::DynamicStruct;
	let mut read = 0;
	for registration in registry.iter().filter(|registration| {
		registration
			.type_info()
			.type_path_table()
			.ident()
			.is_some_and(|ident| {
				ident.starts_with("Cost0") || ident.starts_with("Cost1")
			})
	}) {
		let mut patch = DynamicStruct::default();
		patch.insert("count", 7u32);
		let count = |value: &dyn PartialReflect| -> u64 {
			value
				.reflect_ref()
				.as_struct()
				.ok()
				.and_then(|value| value.field("count"))
				.and_then(|field| field.try_downcast_ref::<u32>())
				.copied()
				.unwrap_or_default() as u64
		};
		match registration.data::<ReflectComponent>() {
			Some(component) => {
				let mut entity = world.entity_mut(entity);
				component.insert(&mut entity, &patch, registry);
				component.apply(&mut entity, &patch);
				read += component
					.reflect(&entity)
					.map(|value| count(value.as_partial_reflect()))
					.unwrap_or_default();
				component.remove(&mut entity);
			}
			None => {
				let mut value =
					registration.data::<ReflectDefault>().unwrap().default();
				value.apply(&patch);
				read += count(value.as_partial_reflect());
			}
		}
	}
	read
}

/// Each name of `names` declared, then written and read as a value.
#[cfg(feature = "cost_dynamic")]
fn held(world: &mut World, entity: Entity, names: &[&str]) -> u64 {
	let mut read = 0;
	for name in names {
		let field = |name: &str, schema| NamedFieldSchema::new(name, schema);
		let schema = ValueSchema::Struct(StructSchema {
			fields: vec![
				field("count", ValueSchema::U64(default())),
				field("text", ValueSchema::String(default())),
				field(
					"ratio",
					ValueSchema::Optional(Box::new(
						ValueSchema::F64(default()),
					)),
				)
				.optional(),
			],
			..default()
		});
		let id = DynamicComponents::register(world, name, schema).unwrap();
		DynamicComponents::set_value(
			world,
			entity,
			id,
			value!({ "count": 7u64, "text": "" }),
		)
		.unwrap();
		read += DynamicComponents::value(world, world.entity(entity), id)
			.and_then(|value| value.get("count"))
			.and_then(|value| value.as_u64().ok())
			.unwrap_or_default();
		world.entity_mut(entity).remove_by_id(id);
	}
	read
}
