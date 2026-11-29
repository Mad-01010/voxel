use winit::event_loop::{ControlFlow, EventLoop};

/// Runs `$body`, and prints how long it took if that was more than `$limit_ms`.
/// Evaluates to whatever `$body` does, so it can wrap an expression in place.
///
/// Defined before the modules on purpose: a `macro_rules!` macro is only visible
/// below where it's written, so every module declared after this can use it.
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

mod blocks;
mod game;
mod meshing;
mod platform;
mod render;
mod ui;
mod world;

pub fn run() -> Result<(), winit::error::EventLoopError> {
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    event_loop.run_app(&mut platform::app::App::Uninitialised)
}
