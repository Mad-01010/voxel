//! Draws lines of text in the top-left corner of the screen, for the F3 debug screen, and
//! other lines wherever they're asked for (the tooltip's name, the status message), using glyphon (which lays text out with cosmic-text and draws the glyphs from a
//! texture atlas it fills as new ones are needed).
//!
//! Takes plain strings and knows nothing about what they say: it must not depend on
//! game code.

use glyphon::{
    Attrs, Buffer, Cache, Color, Family, FontSystem, Metrics, Resolution, Shaping, SwashCache,
    TextArea, TextAtlas, TextBounds, Viewport, fontdb,
};

use crate::render::depth::DEPTH_FORMAT;

/// The font: JetBrains Mono, under the SIL Open Font License 1.1 (see
/// `assets/fonts/JetBrainsMono-OFL.txt`). Monospaced, so columns of numbers line up.
const FONT: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/fonts/JetBrainsMono-Regular.ttf"
));
/// The font's family name, as the font file gives it.
const FONT_FAMILY: &str = "JetBrains Mono";

/// Text size, in logical pixels (multiplied by the window's scale factor).
const FONT_SIZE: f32 = 15.0;
/// Distance from one line's top to the next's, in logical pixels.
const LINE_HEIGHT: f32 = 18.0;
/// Gap between the text and the window's top-left corner, in logical pixels.
const MARGIN: f32 = 6.0;
/// How far the drop shadow sits below and right of the text, in logical pixels.
const SHADOW_OFFSET: f32 = 1.0;
/// The text's colour: off-white, sRGB.
const TEXT_COLOUR: Color = Color::rgb(230, 230, 230);
/// The drop shadow's colour: black, mostly opaque. It keeps the text readable over
/// bright sky and snow, where there's no panel behind it.
const SHADOW_COLOUR: Color = Color::rgba(0, 0, 0, 200);

/// A font database holding only the embedded font, so nothing is read from the
/// system: the text looks the same on every machine, and startup doesn't scan the
/// system's font folders.
fn font_database() -> fontdb::Database {
    let mut db = fontdb::Database::new();
    db.load_font_data(FONT.to_vec());
    db
}

/// A colour made more see-through.
///
/// * `colour`: The colour.
/// * `opacity`: How much of its alpha to keep, 0 to 1.
fn faded(colour: Color, opacity: f32) -> Color {
    let alpha = (f32::from(colour.a()) * opacity) as u8;
    Color::rgba(colour.r(), colour.g(), colour.b(), alpha)
}

/// A line of text somewhere of its own.
#[derive(Clone, Copy, Debug)]
pub struct Label<'a> {
    /// What it says.
    pub text: &'a str,
    /// Its top left, in physical pixels.
    pub at: [f32; 2],
    /// Its text size, in physical pixels.
    pub size: f32,
    /// How solid it is, 0 to 1.
    pub opacity: f32,
}

/// How many [`Label`]s can be on screen at once.
pub const LABELS: usize = 2;

/// The glyphon state for drawing the debug text, and the text it last laid out.
pub struct TextRenderer {
    /// The fonts, and cosmic-text's caches for shaping text with them.
    font_system: FontSystem,
    /// Rasterised glyphs, kept on the CPU until they're copied into the atlas.
    swash_cache: SwashCache,
    /// The screen size, as glyphon's shader reads it.
    viewport: Viewport,
    /// The GPU texture the glyphs are drawn from, filled as new glyphs are needed.
    atlas: TextAtlas,
    /// glyphon's pipeline and vertex buffer.
    renderer: glyphon::TextRenderer,
    /// The laid-out lines.
    buffer: Buffer,
    /// The text `buffer` holds, so it's only laid out again when it changes.
    text: String,
    /// Each label's laid-out line, and what it holds.
    labels: [(Buffer, String); LABELS],
}

impl TextRenderer {
    /// Loads the font and builds glyphon's pipeline, atlas and buffers.
    ///
    /// The pass this is drawn in has a depth attachment, so the pipeline declares a
    /// depth state like the HUD's: compare `Always`, no writes, so text is always on top.
    ///
    /// * `device`: The GPU device.
    /// * `queue`: The GPU queue.
    /// * `colour_format`: The format of the surface the text is drawn onto.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        colour_format: wgpu::TextureFormat,
    ) -> Self {
        let mut font_system =
            FontSystem::new_with_locale_and_db("en-GB".to_string(), font_database());
        let cache = Cache::new(device);
        let viewport = Viewport::new(device, &cache);
        let mut atlas = TextAtlas::new(device, queue, &cache, colour_format);
        let renderer = glyphon::TextRenderer::new(
            &mut atlas,
            device,
            wgpu::MultisampleState::default(),
            Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
        );
        let mut buffer = Buffer::new(&mut font_system, Metrics::new(FONT_SIZE, LINE_HEIGHT));
        // No width or height: lines never wrap and nothing is cut off.
        buffer.set_size(None, None);
        // `from_fn` builds an array by calling a closure once per element: `Buffer` isn't
        // `Copy`, so `[value; 2]` wouldn't do.
        let labels = std::array::from_fn(|_| {
            let mut label = Buffer::new(&mut font_system, Metrics::new(FONT_SIZE, LINE_HEIGHT));
            label.set_size(None, None);
            (label, String::new())
        });
        Self {
            labels,
            font_system,
            swash_cache: SwashCache::new(),
            viewport,
            atlas,
            renderer,
            buffer,
            text: String::new(),
        }
    }

    /// Call once a frame, before the render pass: lays out the lines if they've changed
    /// and uploads the glyphs to draw. With no lines, nothing is drawn.
    ///
    /// A failure (the atlas can't grow) is printed and the text skipped for the frame.
    ///
    /// * `device`: The GPU device, for growing the atlas.
    /// * `queue`: The GPU queue.
    /// * `screen`: The window size in physical pixels, as (width, height).
    /// * `scale`: Physical pixels per logical pixel (the window's scale factor).
    /// * `lines`: The text, one string per line, top to bottom.
    /// * `labels`: Lines to draw elsewhere; `None` for a slot not in use.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: (u32, u32),
        scale: f32,
        lines: &[String],
        labels: [Option<Label<'_>>; LABELS],
    ) {
        self.viewport.update(
            queue,
            Resolution {
                width: screen.0,
                height: screen.1,
            },
        );

        let text = lines.join("\n");
        if text != self.text {
            self.buffer.set_text(
                &text,
                &Attrs::new().family(Family::Name(FONT_FAMILY)),
                // Basic shaping is enough for plain left-to-right text, and faster.
                Shaping::Basic,
                None,
            );
            self.buffer.shape_until_scroll(&mut self.font_system, false);
            self.text = text;
        }

        for ((buffer, held), label) in self.labels.iter_mut().zip(labels) {
            if let Some(label) = label
                && label.text != held.as_str()
            {
                buffer.set_text(
                    label.text,
                    &Attrs::new().family(Family::Name(FONT_FAMILY)),
                    Shaping::Basic,
                    None,
                );
                buffer.shape_until_scroll(&mut self.font_system, false);
                *held = label.text.to_owned();
            }
        }

        // The shadow first, so the text is drawn over it.
        let area = |offset: f32, colour: Color| TextArea {
            buffer: &self.buffer,
            left: (MARGIN + offset) * scale,
            top: (MARGIN + offset) * scale,
            scale,
            bounds: TextBounds::default(),
            default_color: colour,
            custom_glyphs: &[],
        };
        let mut areas = if lines.is_empty() {
            Vec::new()
        } else {
            vec![area(SHADOW_OFFSET, SHADOW_COLOUR), area(0.0, TEXT_COLOUR)]
        };
        // Skip the empty slots, keeping each label with its own buffer.
        for ((buffer, _), label) in self
            .labels
            .iter()
            .zip(labels)
            .filter_map(|(held, label)| Some((held, label?)))
        {
            // The buffer is laid out at the debug text's size and scaled to the label's.
            let scale = label.size / FONT_SIZE;
            let area = |offset: f32, colour: Color| TextArea {
                buffer,
                left: label.at[0] + offset * scale,
                top: label.at[1] + offset * scale,
                scale,
                bounds: TextBounds::default(),
                default_color: faded(colour, label.opacity),
                custom_glyphs: &[],
            };
            areas.push(area(SHADOW_OFFSET, SHADOW_COLOUR));
            areas.push(area(0.0, TEXT_COLOUR));
        }

        if let Err(e) = self.renderer.prepare(
            device,
            queue,
            &mut self.font_system,
            &mut self.atlas,
            &self.viewport,
            areas,
            &mut self.swash_cache,
        ) {
            eprintln!("debug text skipped: {e}");
        }
    }

    /// Draws what [`TextRenderer::prepare`] uploaded.
    ///
    /// * `pass`: The render pass to draw into. Sets its own pipeline and bind groups.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Err(e) = self.renderer.render(&self.atlas, &self.viewport, pass) {
            eprintln!("debug text not drawn: {e}");
        }
    }

    /// Call once a frame, after the frame is submitted: lets the atlas forget glyphs
    /// that weren't used this frame, so it doesn't fill up over time.
    pub fn end_frame(&mut self) {
        self.atlas.trim();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_font_loads_under_the_family_name_we_ask_for() {
        let db = font_database();
        assert_eq!(db.len(), 1, "one face");
        let face = db.faces().next().unwrap();
        assert!(
            face.families.iter().any(|(name, _)| name == FONT_FAMILY),
            "families: {:?}",
            face.families
        );
    }
}
