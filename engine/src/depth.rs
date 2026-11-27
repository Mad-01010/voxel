/// The format of the depth buffer: 32-bit float depth, no stencil.
///
/// Every pipeline that draws into the depth buffer must use this same format in its
/// `depth_stencil` state, so it's shared as a constant rather than repeated.
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The depth buffer for the window: a texture the same size as the surface, used to
/// work out which surface is in front when drawn faces overlap.
#[allow(dead_code)]
pub struct DepthTexture {
    /// The texture itself. Held so the buffer's memory is owned in one place;
    /// drawing only goes through `view`.
    pub texture: wgpu::Texture,
    /// The view the render pass attaches as its depth target.
    pub view: wgpu::TextureView,
}

impl DepthTexture {
    /// Creates a depth buffer of the given size.
    ///
    /// The size must match the surface, so a new one has to be created whenever the
    /// window is resized (the renderer does this in `resize`).
    ///
    /// * `device`: The GPU device to create the texture on.
    /// * `width`: Width in pixels. Must be at least 1.
    /// * `height`: Height in pixels. Must be at least 1.
    pub fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let desc = wgpu::TextureDescriptor {
            label: Some("texture descriptor"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        let texture = device.create_texture(&desc);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let _sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            compare: Some(wgpu::CompareFunction::LessEqual),
            lod_min_clamp: 0.0,
            lod_max_clamp: 100.0,
            ..Default::default()
        });
        Self { texture, view }
    }
}
