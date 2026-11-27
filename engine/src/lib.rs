use winit::event_loop::{ControlFlow, EventLoop};

/// Runs `$body`, and prints how long it took if that was more than `$limit_ms`.
/// Evaluates to whatever `$body` does, so it can wrap an expression in place.
macro_rules! time_if_slow {
    ($label:expr, $limit_ms:expr, $body:expr) => {{
        let start = std::time::Instant::now();
        let out = $body;
        let ms = start.elapsed().as_secs_f32() * 1000.0;
        if ms > $limit_ms {
            eprintln!("  {}: {:.1} ms", $label, ms);
        }
        out
    }};
}

mod ao;
mod app;
mod appearance;
mod camera;
mod chunk;
mod daylight;
mod depth;
mod frame_stats;
mod frustum;
mod game;
mod icons;
mod input;
mod light;
mod light_scheduler;
mod mesh;
mod mesh_input;
mod mesher;
mod meshing;
mod mipmaps;
mod outline;
mod outline_renderer;
mod platform;
mod raycast;
mod renderer;
mod sky_renderer;
mod snapshot;
mod texture;
mod texture_assets;
mod timing;
mod ui;
mod ui_renderer;
mod vertex;
mod world;

pub fn run() -> Result<(), winit::error::EventLoopError> {
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    event_loop.run_app(&mut app::App::Uninitialised)
}
