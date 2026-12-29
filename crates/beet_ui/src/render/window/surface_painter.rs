use super::*;
use beet_core::prelude::*;
#[cfg(any(test, feature = "testing"))]
use bevy::math::IRect;
#[cfg(any(test, feature = "testing"))]
use bevy::math::IVec2;
use bevy::render::camera::CameraRenderGraph;
use bevy::render::renderer::RenderAdapterInfo;
use wgpu_types::DeviceType;

/// Who paints the list a presented surface's frame is ([`DisplayList`]), its
/// layout, hit test and damage the same whoever does.
///
/// The two agree to within a level or two of a channel where a color is seen
/// through, and on a rounded corner by its antialiasing alone.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub enum SurfacePainter {
	/// [`Self::Gpu`] on a gpu, and [`Self::Cpu`] where the adapter is a
	/// software one, which would only rasterize the page the longer way.
	#[default]
	Auto,
	/// The rasterizer, into the surface's bytes, of which the gpu shows what
	/// changed.
	Cpu,
	/// The gpu, from the list, in the phase Bevy's ui pipeline draws.
	Gpu,
}

impl SurfacePainter {
	/// Whether a gpu paints the list on an adapter of `device_type`.
	fn is_gpu(&self, device_type: DeviceType) -> bool {
		match self {
			Self::Auto => device_type != DeviceType::Cpu,
			Self::Cpu => false,
			Self::Gpu => true,
		}
	}

	/// System: a surface is rastered and its camera shows its bytes, unless a
	/// gpu paints it.
	pub(super) fn choose(
		adapter: Option<Res<RenderAdapterInfo>>,
		mut surfaces: Populated<
			(&Self, &mut PixelBuffer, &mut CameraRenderGraph),
			Or<(Changed<Self>, Added<PixelBuffer>)>,
		>,
	) {
		let Some(adapter) = adapter else { return };
		for (painter, mut buffer, mut graph) in surfaces.iter_mut() {
			let is_gpu = painter.is_gpu(adapter.device_type);
			buffer.set_rastered(!is_gpu);
			*graph = match is_gpu {
				true => CameraRenderGraph::new(PaintSurface),
				false => CameraRenderGraph::new(ShowSurface),
			};
		}
	}
}

#[cfg(any(test, feature = "testing"))]
impl SurfacePainter {
	/// Where `shown`, the rgba a surface of `buffer` showed, is more than two
	/// levels of a channel from the rasterizer's own picture of its list, but
	/// for the box about each rounded corner, which each painter antialiases
	/// in its own way.
	pub fn differences(buffer: &PixelBuffer, shown: &[u8]) -> Vec<IVec2> {
		let corners = buffer
			.display_list()
			.into_iter()
			.flat_map(DisplayList::paints)
			.flat_map(|paint| match paint.primitive {
				Primitive::Rect { rect, radii, .. } => {
					Self::rounded_corners(rect, radii)
				}
				Primitive::Ring {
					outer, outer_radii, ..
				} => Self::rounded_corners(outer, outer_radii),
				_ => Vec::new(),
			})
			.collect::<Vec<_>>();
		let width = buffer.size().x as usize;
		buffer
			.to_rgba()
			.chunks_exact(4)
			.zip(shown.chunks_exact(4))
			.enumerate()
			.filter(|(_, (rastered, shown))| {
				rastered
					.iter()
					.zip(*shown)
					.any(|(rastered, shown)| rastered.abs_diff(*shown) > 2)
			})
			.map(|(index, _)| {
				IVec2::new((index % width) as i32, (index / width) as i32)
			})
			.filter(|position| {
				!corners.iter().any(|corner| corner.contains(*position))
			})
			.collect()
	}

	/// The box about each corner of `rect` that `radii` rounds.
	fn rounded_corners(rect: IRect, radii: [f32; 4]) -> Vec<IRect> {
		[
			(rect.min, IVec2::new(1, 1)),
			(IVec2::new(rect.max.x, rect.min.y), IVec2::new(-1, 1)),
			(rect.max, IVec2::new(-1, -1)),
			(IVec2::new(rect.min.x, rect.max.y), IVec2::new(1, -1)),
		]
		.into_iter()
		.zip(hold_radii(radii, rect))
		.filter(|(_, radius)| *radius > 0.)
		.map(|((corner, inward), radius)| {
			IRect::from_corners(corner, corner + inward * (radius as i32 + 1))
		})
		.collect()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A software adapter keeps the rasterizer unless told otherwise.
	#[beet_core::test]
	fn paints_on_a_gpu_that_is_one() {
		SurfacePainter::Auto
			.is_gpu(DeviceType::DiscreteGpu)
			.xpect_true();
		SurfacePainter::Auto.is_gpu(DeviceType::Cpu).xpect_false();
		SurfacePainter::Gpu.is_gpu(DeviceType::Cpu).xpect_true();
	}
}
