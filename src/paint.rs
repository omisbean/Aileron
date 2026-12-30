//! Puts the window's picture on the screen with Direct3D 11. Compared to OpenGL its driver starts faster and takes less memory.
use egui::{
    ClippedPrimitive, Color32, TextureId,
    epaint::{ImageData, ImageDelta, Primitive, Vertex, textures::TexturesDelta},
};
use std::{collections::HashMap, mem::size_of};
use windows::{
    Win32::{
        Foundation::{HMODULE, HWND, RECT, TRUE},
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{GUID, HRESULT, Interface, PCWSTR, Result, s, w},
};

/// The window's text and pictures fit in textures of this size.
pub const SIDE: usize = 2048;

/// The connection to the graphics chip. Making it is the slowest part of opening the window, so it can happen on another thread.
pub struct Card {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    factory: IDXGIFactory1,
}

/// Looked up when needed, because the tray lives in the same file and must not load any of this.
unsafe fn find<F: Copy>(library: PCWSTR, name: windows::core::PCSTR) -> Result<F> {
    const { assert!(size_of::<F>() == size_of::<usize>()) };
    unsafe {
        let f = GetProcAddress(LoadLibraryExW(library, None, LOAD_LIBRARY_SEARCH_SYSTEM32)?, name).ok_or_else(windows::core::Error::from_thread)?;
        Ok(std::mem::transmute_copy(&f))
    }
}

impl Card {
    pub fn open() -> Result<Self> {
        type Factory = unsafe extern "system" fn(*const GUID, *mut *mut std::ffi::c_void) -> HRESULT;
        unsafe {
            let make: Factory = find(w!("dxgi.dll"), s!("CreateDXGIFactory1"))?;
            let mut out = std::ptr::null_mut();
            make(&IDXGIFactory1::IID, &mut out).ok()?;
            let factory = IDXGIFactory1::from_raw(out);
            // With two chips, the one that saves power. The big one can stay asleep.
            let lean = factory.cast::<IDXGIFactory6>().and_then(|f| f.EnumAdapterByGpuPreference::<IDXGIAdapter>(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER)).ok();
            let (device, context) = match lean {
                Some(a) => Self::device(Some(&a), D3D_DRIVER_TYPE_UNKNOWN).or_else(|_| Self::device(None, D3D_DRIVER_TYPE_HARDWARE)),
                None => Self::device(None, D3D_DRIVER_TYPE_HARDWARE),
            }
            // Windows can also draw without a graphics driver.
            .or_else(|_| Self::device(None, D3D_DRIVER_TYPE_WARP))?;
            // The device only works with swap chains from its own factory.
            let factory = device.cast::<IDXGIDevice1>().and_then(|d| {
                // Never let finished pictures wait in line.
                _ = d.SetMaximumFrameLatency(1);
                d.GetAdapter()?.GetParent()
            }).unwrap_or(factory);
            Ok(Self { device, context, factory })
        }
    }

    unsafe fn device(adapter: Option<&IDXGIAdapter>, kind: D3D_DRIVER_TYPE) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
        type Create = unsafe extern "system" fn(*mut std::ffi::c_void, D3D_DRIVER_TYPE, HMODULE, D3D11_CREATE_DEVICE_FLAG, *const D3D_FEATURE_LEVEL, u32, u32, *mut Option<ID3D11Device>, *mut D3D_FEATURE_LEVEL, *mut Option<ID3D11DeviceContext>) -> HRESULT;
        unsafe {
            let create: Create = find(w!("d3d11.dll"), s!("D3D11CreateDevice"))?;
            let levels = [D3D_FEATURE_LEVEL_11_0];
            // One thread draws a small picture now and then. The driver needs no helpers for that.
            let flags = D3D11_CREATE_DEVICE_SINGLETHREADED | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS;
            let (mut device, mut context) = (None, None);
            let adapter = adapter.map_or(std::ptr::null_mut(), |a| a.as_raw());
            create(adapter, kind, HMODULE::default(), flags, levels.as_ptr(), levels.len() as u32, D3D11_SDK_VERSION, &mut device, std::ptr::null_mut(), &mut context).ok()?;
            Ok((some(device)?, some(context)?))
        }
    }
}

fn some<T>(v: Option<T>) -> Result<T> {
    v.ok_or_else(|| windows::Win32::Foundation::E_POINTER.into())
}

/// A buffer that is written anew for every picture and grows when needed.
struct Buffer {
    kind: D3D11_BIND_FLAG,
    size: usize,
    buffer: Option<ID3D11Buffer>,
}

impl Buffer {
    const fn new(kind: D3D11_BIND_FLAG) -> Self {
        Self { kind, size: 0, buffer: None }
    }
    /// Gives `fill` room for `len` bytes.
    unsafe fn write(&mut self, card: &Card, len: usize, fill: impl FnOnce(*mut u8)) -> Result<()> {
        unsafe {
            if len > self.size || self.buffer.is_none() {
                self.buffer = None;
                self.size = (len * 5 / 4).next_multiple_of(4096);
                let how = D3D11_BUFFER_DESC { ByteWidth: self.size as u32, Usage: D3D11_USAGE_DYNAMIC, BindFlags: self.kind.0 as u32, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() };
                card.device.CreateBuffer(&how, None, Some(&mut self.buffer))?;
            }
            let buffer = self.buffer.as_ref().ok_or(windows::Win32::Foundation::E_POINTER)?;
            let mut to = D3D11_MAPPED_SUBRESOURCE::default();
            card.context.Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut to))?;
            fill(to.pData.cast());
            card.context.Unmap(buffer, 0);
            Ok(())
        }
    }
}

struct Texture {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    size: [usize; 2],
}

pub struct Painter {
    card: Card,
    chain: IDXGISwapChain,
    target: Option<ID3D11RenderTargetView>,
    size: [u32; 2],
    layout: ID3D11InputLayout,
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
    raster: ID3D11RasterizerState,
    sampler: ID3D11SamplerState,
    blend: ID3D11BlendState,
    vertices: Buffer,
    indices: Buffer,
    textures: HashMap<TextureId, Texture>,
    /// A fingerprint of the picture on the screen.
    shown: u64,
}

const FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;
/// Windows 11 can switch older kinds of windows to a faster one that can't be see-through. It leaves windows with this alone.
const KIND: DXGI_SWAP_CHAIN_FLAG = DXGI_SWAP_CHAIN_FLAG_GDI_COMPATIBLE;

impl Painter {
    pub fn new(card: Card, hwnd: HWND, size: [u32; 2]) -> Result<Self> {
        const VERTEX: &[u8] = include_bytes!("../assets/shaders/vs.bin");
        const PIXEL: &[u8] = include_bytes!("../assets/shaders/ps.bin");
        let size = size.map(|s| s.max(1));
        unsafe {
            // Copied to the window's own surface, which Windows blends over the blur behind it.
            let how = DXGI_SWAP_CHAIN_DESC {
                BufferDesc: DXGI_MODE_DESC { Width: size[0], Height: size[1], Format: FORMAT, ..Default::default() },
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 1,
                OutputWindow: hwnd,
                Windowed: TRUE,
                SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
                Flags: KIND.0 as u32,
            };
            let mut chain = None;
            card.factory.CreateSwapChain(&card.device, &how, &mut chain).ok()?;
            _ = card.factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
            let field = |name, format, at| D3D11_INPUT_ELEMENT_DESC { SemanticName: name, Format: format, AlignedByteOffset: at, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, ..Default::default() };
            let fields = [field(s!("POSITION"), DXGI_FORMAT_R32G32_FLOAT, 0), field(s!("TEXCOORD"), DXGI_FORMAT_R32G32_FLOAT, 8), field(s!("COLOR"), DXGI_FORMAT_R8G8B8A8_UNORM, 16)];
            let raster = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, ScissorEnable: TRUE, ..Default::default() };
            let edge = D3D11_TEXTURE_ADDRESS_CLAMP;
            let sampler = D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: edge, AddressV: edge, AddressW: edge, MaxLOD: f32::MAX, ComparisonFunc: D3D11_COMPARISON_NEVER, ..Default::default() };
            // Colors already carry their opacity.
            let mut blend = D3D11_BLEND_DESC::default();
            blend.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: TRUE,
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_INV_DEST_ALPHA,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let d = &card.device;
            let (mut a, mut b, mut c, mut e, mut f, mut g) = (None, None, None, None, None, None);
            d.CreateInputLayout(&fields, VERTEX, Some(&mut a))?;
            d.CreateVertexShader(VERTEX, None, Some(&mut b))?;
            d.CreatePixelShader(PIXEL, None, Some(&mut c))?;
            d.CreateRasterizerState(&raster, Some(&mut e))?;
            d.CreateSamplerState(&sampler, Some(&mut f))?;
            d.CreateBlendState(&blend, Some(&mut g))?;
            Ok(Self {
                chain: some(chain)?, target: None, size,
                layout: some(a)?, vertex_shader: some(b)?, pixel_shader: some(c)?, raster: some(e)?, sampler: some(f)?, blend: some(g)?,
                vertices: Buffer::new(D3D11_BIND_VERTEX_BUFFER), indices: Buffer::new(D3D11_BIND_INDEX_BUFFER), textures: HashMap::new(), shown: 0, card,
            })
        }
    }

    /// Follows the window's size. Without one, as while it is minimized, nearly all of its memory is given back.
    pub fn resize(&mut self, size: [u32; 2]) -> Result<()> {
        let size = size.map(|s| s.max(8));
        if size == self.size {
            return Ok(());
        }
        self.target = None;
        self.shown = 0;
        unsafe {
            self.card.context.OMSetRenderTargets(None, None);
            self.chain.ResizeBuffers(1, size[0], size[1], FORMAT, KIND)?;
            if size == [8, 8] {
                self.card.context.ClearState();
                self.card.context.Flush();
                if let Ok(d) = self.card.device.cast::<IDXGIDevice3>() {
                    d.Trim();
                }
            }
        }
        self.size = size;
        Ok(())
    }

    /// Draws the picture unless it is on the screen already. Returns whether it drew.
    pub fn paint(&mut self, picture: &[ClippedPrimitive], points: f32, back: [f32; 4], textures: &mut TexturesDelta) -> Result<bool> {
        for (id, changes) in std::mem::take(&mut textures.set) {
            for change in changes {
                self.take(id, &change)?;
            }
            self.shown = 0;
        }
        let print = fingerprint(picture, back);
        let new = print != self.shown;
        if new {
            unsafe { self.draw(picture, points, back)? };
            self.shown = print;
        }
        for id in std::mem::take(&mut textures.free) {
            self.textures.remove(&id);
        }
        Ok(new)
    }

    /// Notes that the screen lost the picture.
    pub fn forget(&mut self) {
        self.shown = 0;
    }

    unsafe fn draw(&mut self, picture: &[ClippedPrimitive], points: f32, back: [f32; 4]) -> Result<()> {
        let meshes = || picture.iter().filter_map(|p| if let Primitive::Mesh(m) = &p.primitive { Some((p.clip_rect, m)) } else { None });
        let (vertices, indices) = meshes().fold((0, 0), |n, (_, m)| (n.0 + m.vertices.len(), n.1 + m.indices.len()));
        let [width, height] = self.size.map(|s| s as f32);
        unsafe {
            let c = self.card.context.clone();
            if self.target.is_none() {
                let surface: ID3D11Texture2D = self.chain.GetBuffer(0)?;
                self.card.device.CreateRenderTargetView(&surface, None, Some(&mut self.target))?;
            }
            c.ClearRenderTargetView(self.target.as_ref(), &back);
            if indices > 0 {
                // From points, counted from the top left, to what the graphics chip wants.
                let (sx, sy) = (2.0 * points / width, 2.0 * points / height);
                self.vertices.write(&self.card, vertices * size_of::<Vertex>(), |to| {
                    let mut to = to.cast::<Vertex>();
                    for v in meshes().flat_map(|(_, m)| &m.vertices) {
                        to.write(Vertex { pos: egui::pos2(v.pos.x * sx - 1.0, 1.0 - v.pos.y * sy), uv: v.uv, color: v.color });
                        to = to.add(1);
                    }
                })?;
                self.indices.write(&self.card, indices * size_of::<u32>(), |to| {
                    let mut to = to.cast::<u32>();
                    for (_, m) in meshes() {
                        to.copy_from_nonoverlapping(m.indices.as_ptr(), m.indices.len());
                        to = to.add(m.indices.len());
                    }
                })?;
                c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                c.IASetInputLayout(&self.layout);
                c.IASetVertexBuffers(0, 1, Some(&self.vertices.buffer), Some(&(size_of::<Vertex>() as u32)), Some(&0));
                c.IASetIndexBuffer(self.indices.buffer.as_ref(), DXGI_FORMAT_R32_UINT, 0);
                c.VSSetShader(&self.vertex_shader, None);
                c.PSSetShader(&self.pixel_shader, None);
                c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
                c.RSSetState(&self.raster);
                c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: width, Height: height, MaxDepth: 1.0, ..Default::default() }]));
                c.OMSetBlendState(&self.blend, None, u32::MAX);
                c.OMSetRenderTargets(Some(std::slice::from_ref(&self.target)), None);
                let (mut index, mut vertex, mut used) = (0, 0, None);
                for (clip, m) in meshes() {
                    let at = |v: f32, most: f32| (v * points).round().clamp(0.0, most) as i32;
                    let clip = RECT { left: at(clip.min.x, width), top: at(clip.min.y, height), right: at(clip.max.x, width), bottom: at(clip.max.y, height) };
                    if clip.right > clip.left && clip.bottom > clip.top && let Some(t) = self.textures.get(&m.texture_id) {
                        if used.replace(m.texture_id) != Some(m.texture_id) {
                            c.PSSetShaderResources(0, Some(&[Some(t.view.clone())]));
                        }
                        c.RSSetScissorRects(Some(&[clip]));
                        c.DrawIndexed(m.indices.len() as u32, index, vertex);
                    }
                    index += m.indices.len() as u32;
                    vertex += m.vertices.len() as i32;
                }
            }
            // The loop already keeps to the screen's pace, so there is nothing to wait for.
            self.chain.Present(0, DXGI_PRESENT(0)).ok()
        }
    }

    /// Takes over a new or changed texture.
    fn take(&mut self, id: TextureId, change: &ImageDelta) -> Result<()> {
        let ImageData::Color(image) = &change.image;
        let ([w, h], row) = (image.resolution(), (image.width() * size_of::<Color32>()) as u32);
        let pixels = image.pixels().as_ptr().cast();
        unsafe {
            if let (Some([x, y]), Some(t)) = (change.pos, self.textures.get(&id)) {
                debug_assert!(x + w <= t.size[0] && y + h <= t.size[1]);
                let part = D3D11_BOX { left: x as u32, top: y as u32, front: 0, right: (x + w) as u32, bottom: (y + h) as u32, back: 1 };
                self.card.context.UpdateSubresource(&t.texture, 0, Some(&part), pixels, row, 0);
                return Ok(());
            }
            // Smaller copies keep icons smooth where they are drawn small.
            let mips = change.options.mipmap_mode.is_some();
            let how = D3D11_TEXTURE2D_DESC {
                Width: w as u32,
                Height: h as u32,
                MipLevels: if mips { 0 } else { 1 },
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | if mips { D3D11_BIND_RENDER_TARGET.0 } else { 0 }) as u32,
                MiscFlags: if mips { D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32 } else { 0 },
                ..Default::default()
            };
            let (mut texture, mut view) = (None, None);
            self.card.device.CreateTexture2D(&how, None, Some(&mut texture))?;
            let texture = some(texture)?;
            self.card.context.UpdateSubresource(&texture, 0, None, pixels, row, 0);
            self.card.device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
            let view = some(view)?;
            if mips {
                self.card.context.GenerateMips(&view);
            }
            self.textures.insert(id, Texture { texture, view, size: [w, h] });
        }
        Ok(())
    }
}

/// Tells pictures apart without keeping them. Never 0, which stands for no picture.
fn fingerprint(picture: &[ClippedPrimitive], back: [f32; 4]) -> u64 {
    let mut h = 0u64;
    let mut add = |v: u64| h = (h.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    let two = |a: f32, b: f32| (a.to_bits() as u64) << 32 | b.to_bits() as u64;
    add(two(back[0], back[3]));
    for p in picture {
        let Primitive::Mesh(m) = &p.primitive else { continue };
        let r = p.clip_rect;
        add(two(r.min.x, r.min.y));
        add(two(r.max.x, r.max.y));
        add(match m.texture_id {
            TextureId::Managed(n) => n,
            TextureId::User(n) => !n,
        });
        add((m.vertices.len() as u64) << 32 | m.indices.len() as u64);
        for v in &m.vertices {
            add(two(v.pos.x, v.pos.y));
            add(two(v.uv.x, v.uv.y));
            add(u32::from_le_bytes(v.color.to_array()) as u64);
        }
    }
    h.max(1)
}
