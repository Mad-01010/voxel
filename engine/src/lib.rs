pub mod blocks;
pub mod game;
pub mod meshing;
pub mod platform;
pub mod render;
pub mod ui;
pub mod world;

// ---- old module names, so existing `crate::x::...` paths keep compiling ----
// Delete each one once nothing uses it (rename `crate::chunk` to `crate::world::chunk`
// and so on); the compiler then tells you about any you missed.
pub use blocks::{appearance, plants};
pub use game::camera;
pub use meshing::{ao, mesh, mesh_input, mesher};
pub use platform::{app, frame_stats, input, timing};
pub use render as renderer;
pub use render::outline as outline_renderer;
pub use render::sky as sky_renderer;
pub use render::ui as ui_renderer;
pub use render::{depth, frustum, mipmaps, texture, texture_assets, vertex};
pub use ui::{icons, outline};
pub use world::generation as gen_scheduler;
pub use world::{calendar, chunk, daylight, light, light_scheduler, raycast, snapshot};
