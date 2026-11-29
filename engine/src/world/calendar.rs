//! The time of year, for whatever changes with the seasons: leaf colours (in the
//! shader) and which stage of its life a plant is in (when it's meshed).
//!
//! For now it's locked: there's no calendar yet, just a fixed point in the year.

/// How far through the year it is, 0 to 1: TFC's `getCalendarFractionOfYear`. 0 is the
/// start of spring in TFC's calendar, so 0.8 is mid-autumn.
///
/// Read by the renderer (it goes to the shader in `camera.sky.w`) and by the mesher
/// (plants). When it changes for real, chunks with plants will need meshing again.
pub const TIME_OF_YEAR: f32 = 0.5;
