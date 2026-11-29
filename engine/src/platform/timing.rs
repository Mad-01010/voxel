pub fn _timed<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let t = std::time::Instant::now();
    let out = f();
    let ms = t.elapsed().as_secs_f32() * 1000.0;
    if ms > 0.5 {
        eprintln!("{label}: {ms:.2} ms");
    }
    out
}
