//! The first layer: biomes straight from the region simulation (TFC's `RegionLayer`
//! and `RegionBiomeLayer` together).

use std::sync::Arc;

use super::{BiomeArea, Layer};
use crate::region::RegionGenerator;

/// Reads each grid point's biome from the region simulation. Its coordinates are grid
/// coordinates: one cell per 128 blocks.
pub struct RegionLayer {
    /// The region simulation. Shared, since chunk generation will run on many threads.
    pub generator: Arc<RegionGenerator>,
}

impl Layer for RegionLayer {
    fn area(&self, x0: i32, z0: i32, width: usize, height: usize) -> BiomeArea {
        BiomeArea::from_fn(x0, z0, width, height, |gx, gz| {
            let region = self.generator.region_at(gx, gz);
            let point = region
                .at(gx, gz)
                .expect("a region always contains its own grid points");
            point
                .biome
                .expect("every land and ocean point has a biome once the region is finished")
        })
    }
}
