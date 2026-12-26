use super::*;
use beet_core::prelude::*;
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
	/// [`Self::Gpu`] on a gpu, and [`Self::Raster`] where the adapter is a
	/// software one, which would only rasterize the page the longer way.
	#[default]
	Auto,
	/// The cpu, into the surface's bytes, of which the gpu shows what changed.
	Raster,
	/// The gpu, from the list, through Bevy's ui pipeline.
	Gpu,
}

impl SurfacePainter {
	/// Whether a gpu paints the list on an adapter of `device_type`.
	fn is_gpu(&self, device_type: DeviceType) -> bool {
		match self {
			Self::Auto => device_type != DeviceType::Cpu,
			Self::Raster => false,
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
