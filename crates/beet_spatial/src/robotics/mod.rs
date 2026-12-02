//! A depth sensor's reading and the scorer that steers by it, behind the
//! `robotics` feature: kept for a body that reports a depth sensor, ie a robot
//! avoiding obstacles. Implementation agnostic, a simulation and an esp32
//! write the same [`DepthValue`].
mod depth;
pub use depth::*;
mod depth_sensor_scorer;
use beet_core::prelude::*;
pub use depth_sensor_scorer::*;

/// Registers the robotics components.
pub struct RoboticsPlugin;

impl Plugin for RoboticsPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<DepthValue>()
			.register_type::<DepthSensorScorer>();
	}
}
