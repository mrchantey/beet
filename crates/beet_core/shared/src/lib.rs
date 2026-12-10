#![no_std]
#![doc = include_str!("../README.md")]
extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

#[cfg(feature = "tokens")]
mod attribute_group;
#[cfg(feature = "tokens")]
mod attribute_map;
pub mod def_name_ext;
pub mod digest_ext;
#[cfg(feature = "tokens")]
mod named_field;
/// Package configuration extensions for Cargo.toml parsing.
#[cfg(all(feature = "std", feature = "tokens"))]
pub mod pkg_ext;
#[cfg(feature = "tokens")]
mod prop;
#[cfg(feature = "tokens")]
mod synhow;

pub mod prelude {
	#[cfg(feature = "tokens")]
	pub use crate::attribute_group::*;
	#[cfg(feature = "tokens")]
	pub use crate::attribute_map::*;
	pub use crate::def_name_ext;
	#[cfg(feature = "tokens")]
	pub use crate::named_field::*;
	#[cfg(all(feature = "std", feature = "tokens"))]
	pub use crate::pkg_ext;
	#[cfg(feature = "tokens")]
	pub use crate::prop::*;
	#[cfg(feature = "tokens")]
	pub use crate::synbail;
	#[cfg(feature = "tokens")]
	pub use crate::synhow;
}
