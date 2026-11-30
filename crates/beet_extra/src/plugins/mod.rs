// always compiled: `BeetExtraPlugin` selects its members by feature flag, so the
// thread-only (`thread`, no `bevy_default`) build still gets the plugin.
mod beet_extra_plugin;
pub use self::beet_extra_plugin::*;

// the headless action examples (`examples/action/*.bsx`): the example actions,
// components and templates. Only beet_action/beet_core, so always compiled and
// added unconditionally by `BeetExtraPlugin`.
mod action_examples;
pub use self::action_examples::*;

// the spatial/render example set: only compiled with the bevy render stack.
#[cfg(feature = "bevy_default")]
pub mod beet_extra_bevy_default_plugin;
#[cfg(feature = "bevy_default")]
#[allow(unused_imports)]
pub use self::beet_extra_bevy_default_plugin::*;

// the agent-thread example tools: headless-friendly, so independent of bevy_default.
#[cfg(feature = "thread")]
mod thread_examples;
#[cfg(feature = "thread")]
pub use self::thread_examples::*;

// the render body for the agnostic `<SetDrive>` action (`beet_action::SetDrive`): a
// `CharacterDrive` that integrates the agent's commanded velocity into a `Transform`
// and animates it. Render-only, so gated on `bevy_default` and wired by
// `beet_extra_bevy_default_plugin`.
#[cfg(feature = "bevy_default")]
mod character_drive;
#[cfg(feature = "bevy_default")]
pub use self::character_drive::*;

// the agent calculator toolset.
#[cfg(feature = "thread")]
mod agent_examples;
#[cfg(feature = "thread")]
pub use self::agent_examples::*;

// the audio examples (`examples/av/*.bsx`): a microphone looped back through the
// voice pipeline. Native devices, so native-only.
#[cfg(all(feature = "av", not(target_arch = "wasm32")))]
mod av_examples;
#[cfg(all(feature = "av", not(target_arch = "wasm32")))]
pub use self::av_examples::*;
