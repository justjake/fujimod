//! Paint and compositing for EXR2 vector UI batches.
//!
//! Every batch runs the same per-pixel program. A host adapter paints it with
//! the `ui_paint.wgsl` compute kernel; a host without one paints the same
//! operations in `render_cpu`, which mirrors the shader operand for operand so
//! both backends write identical guest bytes.

use crate::{Inputs, RenderedBatch, batch};
use fujimod_emulator_devices::record::{Result, Unsupported};
use fujimod_emulator_gpu::{SurfaceExtent, SurfaceFormat, SurfaceKey, SurfaceLayout};
use fujimod_emulator_graphics::render;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use wgpu::util::DeviceExt;

use std::task::Poll;

#[cfg(not(target_arch = "wasm32"))]
use std::task::{Context, Wake};

struct PaintKernel {
    pipeline: wgpu::ComputePipeline,
}

/// Why the host GPU paint kernel cannot run a batch.
enum KernelError {
    /// No usable host adapter or storage format. The batch paints on the CPU.
    Unavailable(String),
    /// The adapter exists, but the paint pipeline failed to build.
    Failed(String),
}

fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(Unsupported(message.into()))
}

/// Where a vector batch's pixels are painted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PaintBackend {
    HostGpu,
    Cpu,
}

fn cpu_requested_from(value: Option<&str>) -> bool {
    matches!(value, Some("1"))
}

/// `FUJIMOD_EXR2_CPU_GPU=1` forces the CPU paint path for testing.
fn cpu_requested() -> bool {
    cpu_requested_from(std::env::var("FUJIMOD_EXR2_CPU_GPU").ok().as_deref())
}

pub(super) fn prepare() -> Result<()> {
    backend().map(|_| ())
}

fn backend() -> Result<PaintBackend> {
    select_backend(cpu_requested(), kernel_state().map(|_| ()))
}

fn select_backend(
    cpu: bool,
    kernel: std::result::Result<(), &KernelError>,
) -> Result<PaintBackend> {
    if cpu {
        return Ok(PaintBackend::Cpu);
    }
    match kernel {
        Ok(()) => Ok(PaintBackend::HostGpu),
        Err(KernelError::Unavailable(_)) => Ok(PaintBackend::Cpu),
        Err(KernelError::Failed(message)) => fail(format!("Graphics UI GPU paint {message}")),
    }
}

fn kernel() -> Result<&'static PaintKernel> {
    match kernel_state() {
        Ok(kernel) => Ok(kernel),
        Err(KernelError::Unavailable(message) | KernelError::Failed(message)) => {
            fail(format!("Graphics UI GPU paint {message}"))
        }
    }
}

fn kernel_state() -> std::result::Result<&'static PaintKernel, &'static KernelError> {
    static KERNEL: OnceLock<std::result::Result<PaintKernel, KernelError>> = OnceLock::new();
    KERNEL.get_or_init(create_kernel).as_ref()
}

fn create_kernel() -> std::result::Result<PaintKernel, KernelError> {
    let context = fujimod_emulator_gpu::context().map_err(|error| {
        if error.starts_with("host GPU adapter:") || error.starts_with("host GPU device:") {
            KernelError::Unavailable(error)
        } else {
            KernelError::Failed(error)
        }
    })?;
    if !context.supports_read_write_r32uint_storage() {
        return Err(KernelError::Unavailable(
            "host GPU lacks native R32Uint read/write storage support".into(),
        ));
    }
    let device = context.device();
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("EXR2 vector GPU paint"),
        source: wgpu::ShaderSource::Wgsl(include_str!("ui_paint.wgsl").into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("EXR2 vector GPU paint"),
        layout: None,
        module: &shader,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    Ok(PaintKernel { pipeline })
}

fn image_key(texture: &batch::Texture) -> (u64, u32, u32) {
    (texture.source, texture.width, texture.height)
}

fn push_f32(words: &mut Vec<u32>, value: f64) -> Result<()> {
    let narrowed = value as f32;
    if !narrowed.is_finite() {
        return fail("Graphics UI paint coefficient exceeds the GPU float range");
    }
    words.push(narrowed.to_bits());
    Ok(())
}

fn paint_parameters(
    draw: &batch::Draw,
    plan: &render::CoveragePlan,
    raster_offset: u32,
) -> Result<Vec<u32>> {
    let mut words = Vec::with_capacity(41);
    write_paint_parameters(draw, plan, raster_offset, &mut words)?;
    Ok(words)
}

/// Fill `words` with the shader's 41 parameters, reusing its allocation.
fn write_paint_parameters(
    draw: &batch::Draw,
    plan: &render::CoveragePlan,
    raster_offset: u32,
    words: &mut Vec<u32>,
) -> Result<()> {
    words.clear();
    let (target_width, target_height, order) = (draw.target.1, draw.target.2, draw.target.3);
    let mode = if let Some(gradient) = &draw.gradient {
        if gradient.radial.is_some() { 3 } else { 2 }
    } else if draw.texture.is_some() {
        1
    } else {
        0
    };
    let texture_dimensions = draw
        .texture
        .as_ref()
        .map(|texture| [texture.width, texture.height])
        .unwrap_or([0; 2]);
    let valid_dimensions = draw
        .texture
        .as_ref()
        .map(|texture| [texture.valid_width, texture.valid_height])
        .unwrap_or([0; 2]);
    words.extend([
        plan.x0 as u32,
        plan.y0 as u32,
        plan.width as u32,
        plan.height as u32,
        target_width,
        target_height,
        raster_offset,
        plan.samples * plan.samples,
        order,
        u32::from(draw.blend != 0),
        mode,
        texture_dimensions[0],
        texture_dimensions[1],
        valid_dimensions[0] as u32,
        valid_dimensions[1] as u32,
    ]);
    if let Some(texture) = &draw.texture {
        for value in texture.matrix {
            push_f32(words, value)?;
        }
    } else {
        words.extend([0; 6]);
    }
    if let Some(gradient) = &draw.gradient {
        let (a, c, e, f) = gradient.coefficients;
        for value in [a, c, e, f] {
            push_f32(words, value)?;
        }
        words.extend([gradient.spread, u32::from(gradient.premultiplied)]);
    } else {
        // Word 26 straightens premultiplied texels too.
        words.extend([0; 5]);
        words.push(u32::from(
            draw.texture
                .as_ref()
                .is_some_and(|texture| texture.premultiplied),
        ));
    }
    if let Some(radial) = draw
        .gradient
        .as_ref()
        .and_then(|gradient| gradient.radial.as_ref())
    {
        push_f32(words, radial.quadratics[0])?;
        push_f32(words, radial.quadratics[1])?;
        words.push(
            u32::from(radial.zero_x)
                | (u32::from(radial.zero_y) << 1)
                | (u32::from(radial.negative_denominator) << 2),
        );
    } else {
        words.extend([0; 3]);
    }
    words.push(u32::from(draw.color_transform.is_some()));
    if let Some(transform) = &draw.color_transform {
        for value in transform.scale.into_iter().chain(transform.bias) {
            push_f32(words, value)?;
        }
    } else {
        words.extend([0; 8]);
    }
    words.push(u32::from_le_bytes(draw.color));
    words.push(draw.target_format as u32);
    if words.len() != 41 {
        return fail("Graphics UI GPU paint parameters have an invalid extent");
    }
    Ok(())
}

fn paint_data(draw: &batch::Draw, image: Option<&[u8]>) -> Result<Vec<u32>> {
    let mut words = Vec::new();
    write_paint_data(draw, image, &mut words)?;
    Ok(words)
}

/// Fill `words` with the shader's ramp table or sampled image, reusing its
/// allocation.
fn write_paint_data(draw: &batch::Draw, image: Option<&[u8]>, words: &mut Vec<u32>) -> Result<()> {
    words.clear();
    if let Some(gradient) = &draw.gradient {
        if gradient.colors.len() != 128 {
            return fail("Graphics UI gradient paint does not contain 128 RGBA entries");
        }
        words.extend(gradient.colors.iter().map(|rgba| {
            u32::from(rgba[0])
                | (u32::from(rgba[1]) << 8)
                | (u32::from(rgba[2]) << 16)
                | (u32::from(rgba[3]) << 24)
        }));
        return Ok(());
    }
    if let Some(texture) = &draw.texture {
        let bytes =
            image.ok_or_else(|| Unsupported("Graphics UI texture snapshot is missing".into()))?;
        let expected = texture.width as usize * texture.height as usize * 4;
        if bytes.len() != expected {
            return fail("Graphics UI texture paint snapshot is incomplete");
        }
        words.extend(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| u32::from_le_bytes(*pixel)),
        );
        return Ok(());
    }
    words.push(0);
    Ok(())
}

/// A guest target being painted on the CPU, in its Morton guest layout.
struct CpuTarget {
    key: SurfaceKey,
    bytes: Vec<u8>,
}

impl CpuTarget {
    fn bytes_per_pixel(&self) -> usize {
        self.key.format.bytes_per_pixel() as usize
    }

    fn pixel_offset(&self, x: i64, y: i64) -> usize {
        let width = self.key.extent.width as usize;
        render::morton(width, x as usize, y as usize) * self.bytes_per_pixel()
    }

    fn store(&mut self, x: i64, y: i64, word: u32) {
        let offset = self.pixel_offset(x, y);
        let width = self.bytes_per_pixel().min(4);
        for lane in 0..width {
            self.bytes[offset + lane] = (word >> (8 * lane)) as u8;
        }
    }
}

fn parameter_float(params: &[u32], index: usize) -> f32 {
    f32::from_bits(params[index])
}

fn packed_rgba(word: u32) -> [f32; 4] {
    [
        (word & 255) as f32 / 255.0,
        ((word >> 8) & 255) as f32 / 255.0,
        ((word >> 16) & 255) as f32 / 255.0,
        (word >> 24) as f32 / 255.0,
    ]
}

fn texture_rgba(word: u32) -> [f32; 4] {
    [
        ((word >> 24) & 255) as f32 / 255.0,
        ((word >> 16) & 255) as f32 / 255.0,
        ((word >> 8) & 255) as f32 / 255.0,
        (word & 255) as f32 / 255.0,
    ]
}

fn morton_index(width: u32, x: u32, y: u32) -> u32 {
    let local = (x & 1)
        | ((y & 1) << 1)
        | ((x & 2) << 1)
        | ((y & 2) << 2)
        | ((x & 4) << 2)
        | ((y & 4) << 3);
    ((y >> 3) * (width >> 3) + (x >> 3)) * 64 + local
}

/// The shader's per-draw inputs, with the loop-invariant parameter loads and
/// branch conditions resolved once. Every float expression keeps the WGSL
/// operand order, so the values match the shader bit for bit.
struct PaintOp<'a> {
    params: &'a [u32],
    data: &'a [u32],
    mode: u32,
    gradient: [f32; 4],
    /// The radial root's quadratics and its zero/negative flags, for mode 3.
    radial: Option<([f32; 2], u32)>,
    spread: u32,
    premultiplied: bool,
    texture: [f32; 6],
    texture_extent: [i32; 4],
    solid: [f32; 4],
    color_transform: Option<[f32; 8]>,
    packed: bool,
    swapped: bool,
    blend: bool,
}

impl<'a> PaintOp<'a> {
    fn new(params: &'a [u32], data: &'a [u32]) -> Self {
        let transform = (params[30] != 0).then(|| {
            let mut values = [0.0f32; 8];
            for (index, value) in values.iter_mut().enumerate() {
                *value = parameter_float(params, 31 + index);
            }
            values
        });
        Self {
            params,
            data,
            mode: params[10],
            gradient: [
                parameter_float(params, 21),
                parameter_float(params, 22),
                parameter_float(params, 23),
                parameter_float(params, 24),
            ],
            radial: (params[10] == 3).then(|| {
                (
                    [parameter_float(params, 27), parameter_float(params, 28)],
                    params[29],
                )
            }),
            spread: params[25],
            premultiplied: params[26] != 0,
            texture: [
                parameter_float(params, 15),
                parameter_float(params, 16),
                parameter_float(params, 17),
                parameter_float(params, 18),
                parameter_float(params, 19),
                parameter_float(params, 20),
            ],
            texture_extent: [
                params[11] as i32,
                params[12] as i32,
                params[13] as i32,
                params[14] as i32,
            ],
            solid: packed_rgba(params[39]),
            color_transform: transform,
            packed: params[40] == 3,
            swapped: params[8] != 0,
            blend: params[9] != 0,
        }
    }

    fn transform(&self, color: [f32; 4]) -> [f32; 4] {
        let Some(transform) = self.color_transform else {
            return color;
        };
        let mut result = [0.0f32; 4];
        for channel in 0..4 {
            result[channel] =
                (color[channel] * transform[channel] + transform[4 + channel]).clamp(0.0, 1.0);
        }
        result
    }

    /// The gradient's `t = a x + c + e y + f`, in the shader's operand order.
    fn gradient_amount(&self, x: f32, y: f32) -> f32 {
        let [a, c, e, f] = self.gradient;
        let mut amount = a * x + c + e * y + f;
        if let Some(([qx, qy], flags)) = self.radial {
            let u = a * x + c;
            let v = e * y + f;
            let cross = if flags & 3 == 0 { 2.0 * u * v } else { 0.0 };
            let root = (qx * u * u + qy * v * v + cross).max(0.0).sqrt();
            let mut linear = 0.0f32;
            if flags & 1 == 0 {
                linear += u;
            }
            if flags & 2 == 0 {
                linear += v;
            }
            amount = if flags & 4 != 0 {
                linear - root
            } else {
                linear + root
            };
        }
        if self.spread == 0 {
            amount = amount.clamp(0.0, 1.0);
        } else if self.spread == 1 {
            amount -= amount.floor();
        } else {
            let remainder = amount - (amount / 2.0).floor() * 2.0;
            amount = 1.0 - (remainder - 1.0).abs();
        }
        amount
    }

    fn gradient_color(&self, x: f32, y: f32) -> [f32; 4] {
        let amount = self.gradient_amount(x, y);
        let position = (amount * 127.0 + 0.5).clamp(0.0, 127.0);
        let low = position.floor() as usize;
        let high = (low + 1).min(127);
        let fraction = position - low as f32;
        let first = packed_rgba(self.data[low]);
        let second = packed_rgba(self.data[high]);
        let mut color = [0.0f32; 4];
        for channel in 0..4 {
            color[channel] = first[channel] * (1.0 - fraction) + second[channel] * fraction;
        }
        if self.premultiplied {
            if color[3] != 0.0 {
                for channel in 0..3 {
                    color[channel] /= color[3];
                }
            } else {
                color = [0.0; 4];
            }
        }
        self.transform(color)
    }

    fn texture_color(&self, x: f32, y: f32) -> [f32; 4] {
        let [a, b, c, d, e, f] = self.texture;
        let u = (a * x + b * y + c).floor() as i32;
        let v = (d * x + e * y + f).floor() as i32;
        let [width, height, valid_width, valid_height] = self.texture_extent;
        let valid = u >= 0 && v >= 0 && u < valid_width && v < valid_height;
        let source_x = u.clamp(0, width - 1) as u32;
        let source_y = v.clamp(0, height - 1) as u32;
        let index = morton_index(width as u32, source_x, source_y) as usize;
        let mut color = texture_rgba(self.data[index]);
        if self.premultiplied {
            if color[3] != 0.0 {
                for channel in 0..3 {
                    color[channel] /= color[3];
                }
            } else {
                color = [0.0; 4];
            }
        }
        if !valid {
            color = [0.0; 4];
        }
        self.transform(color)
    }

    fn color(&self, x: f32, y: f32) -> [f32; 4] {
        match self.mode {
            2 => self.gradient_color(x, y),
            3 => self.gradient_color(x, y),
            1 => self.texture_color(x, y),
            _ => self.transform(self.solid),
        }
    }

    fn destination(&self, word: u32) -> [f32; 4] {
        if self.packed {
            let mut color = [
                ((word >> 12) & 15) as f32 / 15.0,
                ((word >> 8) & 15) as f32 / 15.0,
                ((word >> 4) & 15) as f32 / 15.0,
                (word & 15) as f32 / 15.0,
            ];
            if self.swapped {
                color = [color[1], color[2], color[3], color[0]];
            }
            color
        } else {
            let color = packed_rgba(word);
            if self.swapped {
                [color[2], color[1], color[0], color[3]]
            } else {
                [color[3], color[2], color[1], color[0]]
            }
        }
    }

    fn pack(&self, rgba: [u32; 4]) -> u32 {
        if self.packed {
            let nibble = rgba.map(|value| value >> 4);
            if self.swapped {
                nibble[3] << 12 | nibble[0] << 8 | nibble[1] << 4 | nibble[2]
            } else {
                nibble[0] << 12 | nibble[1] << 8 | nibble[2] << 4 | nibble[3]
            }
        } else if self.swapped {
            rgba[3] << 24 | rgba[0] << 16 | rgba[1] << 8 | rgba[2]
        } else {
            rgba[0] << 24 | rgba[1] << 16 | rgba[2] << 8 | rgba[3]
        }
    }

    /// The word a fully covered, opaque solid writes. At coverage one and
    /// alpha one the shader reduces `out_alpha` to one and `out_rgb` to the
    /// source, for both SRC and SRC_OVER. A color transform rounds through a
    /// different path, so it keeps the general blend.
    fn opaque_solid_word(&self) -> Option<u32> {
        if self.mode != 0 || self.color_transform.is_some() || self.solid[3] != 1.0 {
            return None;
        }
        let word = self.params[39];
        let source = [
            word & 255,
            (word >> 8) & 255,
            (word >> 16) & 255,
            (word >> 24) & 255,
        ];
        let rgba = self.solid.map(quantize);
        // `quantize` must round each channel back to its stored byte.
        (rgba == source).then(|| self.pack(rgba))
    }
}

fn quantize(value: f32) -> u32 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u32
}

/// Paint one covered pixel with the shader's straight SRC/SRC_OVER blend.
fn paint_pixel(op: &PaintOp<'_>, target: &mut CpuTarget, x: i64, y: i64, coverage_fraction: f32) {
    let offset = target.pixel_offset(x, y);
    let width = target.bytes_per_pixel().min(4);
    let mut lanes = [0u8; 4];
    lanes[..width].copy_from_slice(&target.bytes[offset..offset + width]);
    let destination = op.destination(u32::from_le_bytes(lanes));
    let source = op.color(x as f32 + 0.5, y as f32 + 0.5);
    let alpha = source[3] * coverage_fraction;
    if op.blend && alpha == 0.0 {
        return;
    }
    let retained = if op.blend {
        1.0 - alpha
    } else {
        1.0 - coverage_fraction
    };
    let output_alpha = alpha + destination[3] * retained;
    let mut output_rgb = [0.0f32; 3];
    if output_alpha != 0.0 {
        for channel in 0..3 {
            output_rgb[channel] = (source[channel] * alpha
                + destination[channel] * destination[3] * retained)
                / output_alpha;
        }
    }
    let rgba = [
        quantize(output_rgb[0]),
        quantize(output_rgb[1]),
        quantize(output_rgb[2]),
        quantize(output_alpha),
    ];
    let packed = op.pack(rgba);
    for lane in 0..width {
        target.bytes[offset + lane] = (packed >> (8 * lane)) as u8;
    }
}

/// Paint a whole batch on the CPU, mirroring `ui_paint.wgsl` per pixel.
fn render_cpu(draws: &[batch::Draw], snapshots: Snapshots) -> Result<RenderedBatch> {
    let Snapshots {
        targets,
        target_slots,
        textures,
    } = snapshots;
    let mut targets: Vec<CpuTarget> = targets
        .into_iter()
        .map(|(key, bytes)| CpuTarget { key, bytes })
        .collect();
    let mut touched_halfwords = 0u64;
    let mut params = Vec::with_capacity(41);
    let mut data = Vec::new();
    for draw in draws {
        let plan = render::coverage_plan(draw)?;
        check_plan(&plan)?;
        if plan.is_empty() {
            continue;
        }
        let counts = render::fill_counts(
            &plan.edges,
            plan.nonzero,
            plan.x0,
            plan.y0,
            i64::from(plan.samples),
            plan.width,
            plan.height,
        )?;
        write_paint_parameters(draw, &plan, 0, &mut params)?;
        let image = draw
            .texture
            .as_ref()
            .and_then(|texture| textures.get(&image_key(texture)))
            .map(Vec::as_slice);
        write_paint_data(draw, image, &mut data)?;
        let op = PaintOp::new(&params, &data);
        let opaque_solid = op.opaque_solid_word();
        let target_index = *target_slots
            .get(&draw.target.0)
            .ok_or_else(|| Unsupported("Graphics UI target lookup failed".into()))?;
        let target = &mut targets[target_index];
        let maximum = plan.samples * plan.samples;
        let halfwords = if draw.target_format == batch::TargetFormat::Rgba8 {
            2
        } else {
            1
        };
        for row in 0..plan.height {
            let y = plan.y0 + row as i64;
            let start = row * plan.width;
            let span = &counts[start..start + plan.width];
            let inside = &plan.clip_mask()[start..start + plan.width];
            for (column, (&count, &inside)) in span.iter().zip(inside).enumerate() {
                if count == 0 || !inside {
                    continue;
                }
                touched_halfwords += halfwords;
                let coverage_byte = u32::from(count) * 255 / maximum;
                if coverage_byte == 0 {
                    continue;
                }
                let x = plan.x0 + column as i64;
                if coverage_byte == 255
                    && let Some(word) = opaque_solid
                {
                    target.store(x, y, word);
                    continue;
                }
                paint_pixel(&op, target, x, y, coverage_byte as f32 / 255.0);
            }
        }
    }
    let output = targets
        .into_iter()
        .map(|target| (target.key.guest_address, Arc::new(target.bytes)))
        .collect();
    Ok((output, touched_halfwords * 2))
}

/// The per-draw bounds both backends rely on: the shader's storage limits and
/// the CPU path's integer coverage arithmetic share them.
fn check_plan(plan: &render::CoveragePlan) -> Result<()> {
    if !matches!(plan.samples, 1 | 2 | 4) {
        return fail("Graphics UI uses an unsupported coverage sample grid");
    }
    let bounds = plan.bounds();
    if bounds[1] > 2048 || bounds[3] > 2048 {
        return fail("Graphics UI coverage exceeds the 2048 pixel bound");
    }
    if plan.edges.iter().any(|&(start, end)| {
        [start.0, start.1, end.0, end.1]
            .iter()
            .any(|v| v.abs() > 16_777_216.0)
    }) {
        return fail("Graphics UI fill edge exceeds the paint coordinate range");
    }
    Ok(())
}

/// Paint a complete EXR2 vector batch, keeping coverage and pixels on the host.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn render(
    draws: &[batch::Draw],
    cpu: i64,
    host: &mut dyn Inputs,
) -> Result<RenderedBatch> {
    block_on(render_async(draws, cpu, host))
}

/// Host-side target and image snapshots for one batch, in first-use order.
struct Snapshots {
    targets: Vec<(SurfaceKey, Vec<u8>)>,
    target_slots: HashMap<u64, usize>,
    textures: HashMap<(u64, u32, u32), Vec<u8>>,
}

/// Read each target and image once, before any draw of the batch writes it.
fn snapshots(draws: &[batch::Draw], cpu: i64, host: &mut dyn Inputs) -> Result<Snapshots> {
    let mut targets = Vec::<(SurfaceKey, Vec<u8>)>::new();
    let mut target_slots = HashMap::<u64, usize>::new();
    let mut textures = HashMap::<(u64, u32, u32), Vec<u8>>::new();
    for draw in draws {
        let (address, width, height, _) = draw.target;
        if let std::collections::hash_map::Entry::Vacant(entry) = target_slots.entry(address) {
            let length = (width as u64)
                .checked_mul(height as u64)
                .and_then(|count| count.checked_mul(draw.target_format.bytes_per_pixel()))
                .ok_or_else(|| Unsupported("Graphics UI target size overflow".into()))?;
            let bytes = host.read(cpu, address, length).map_err(Unsupported)?;
            if bytes.len() as u64 != length {
                return fail("Graphics UI destination snapshot is incomplete");
            }
            let key = SurfaceKey {
                guest_address: address,
                format: match draw.target_format {
                    batch::TargetFormat::Rgba8 => SurfaceFormat::Rgba8,
                    batch::TargetFormat::Rgba4444 => SurfaceFormat::Rgba4,
                },
                extent: SurfaceExtent { width, height },
                layout: SurfaceLayout::Morton8x8,
            };
            entry.insert(targets.len());
            targets.push((key, bytes));
        }
        if let Some(texture) = &draw.texture {
            let key = image_key(texture);
            if let std::collections::hash_map::Entry::Vacant(entry) = textures.entry(key) {
                let length = (texture.width as u64)
                    .checked_mul(texture.height as u64)
                    .and_then(|count| count.checked_mul(4))
                    .ok_or_else(|| Unsupported("Graphics UI texture size overflow".into()))?;
                let bytes = host
                    .read(cpu, texture.source, length)
                    .map_err(Unsupported)?;
                if bytes.len() as u64 != length {
                    return fail("Graphics UI texture snapshot is incomplete");
                }
                entry.insert(bytes);
            }
        }
    }
    Ok(Snapshots {
        targets,
        target_slots,
        textures,
    })
}

/// Paint a complete EXR2 vector batch without blocking WebGPU readback.
pub(super) async fn render_async(
    draws: &[batch::Draw],
    cpu: i64,
    host: &mut dyn Inputs,
) -> Result<RenderedBatch> {
    let snapshots = snapshots(draws, cpu, host)?;
    if backend()? == PaintBackend::Cpu {
        return render_cpu(draws, snapshots);
    }
    render_gpu(draws, snapshots).await
}

// The submission guard is held across the readback awaits on purpose: it keeps
// GPU paints serialized until their results are mapped back.
#[allow(clippy::await_holding_lock)]
async fn render_gpu(draws: &[batch::Draw], snapshots: Snapshots) -> Result<RenderedBatch> {
    let Snapshots {
        targets: target_bytes,
        target_slots,
        textures: texture_bytes,
    } = snapshots;
    let context = fujimod_emulator_gpu::context()
        .map_err(|error| Unsupported(format!("Graphics UI GPU paint {error}")))?;
    let _submission = context
        .acquire()
        .map_err(|error| Unsupported(format!("Graphics UI GPU paint {error}")))?;
    for (key, bytes) in &target_bytes {
        context
            .get_or_create_target(*key, Some(bytes))
            .map_err(|error| Unsupported(format!("Graphics UI GPU paint {error}")))?;
    }

    let plans = render::coverage_plans(draws)?;
    let device = context.device();
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("EXR2 vector GPU paint"),
    });
    // Coverage controls both the pixels and the guest-visible completion time.
    // The reference scanline rasterizer produces the same counts for each run.
    let mut counts = Vec::<u32>::new();
    let mut rasters = Vec::with_capacity(plans.len());
    for plan in &plans {
        check_plan(plan)?;
        let length = plan
            .width
            .checked_mul(plan.height)
            .and_then(|n| n.checked_add(counts.len()))
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| Unsupported("Graphics UI coverage size overflow".into()))?;
        let limits = device.limits();
        if length > limits.max_storage_buffer_binding_size as usize
            || length as u64 > limits.max_buffer_size
        {
            return fail("Graphics UI coverage exceeds host GPU limits");
        }
        let offset = u32::try_from(counts.len())
            .map_err(|_| Unsupported("Graphics UI coverage offset overflow".into()))?;
        let values = if plan.is_empty() {
            Vec::new()
        } else {
            render::fill_counts(
                &plan.edges,
                plan.nonzero,
                plan.x0,
                plan.y0,
                i64::from(plan.samples),
                plan.width,
                plan.height,
            )?
        };
        rasters.push((offset, values.len()));
        counts.extend(values.into_iter().map(u32::from));
    }
    let coverage_bytes = words_as_bytes(&counts);
    let coverage_buffer = (!counts.is_empty()).then(|| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("EXR2 vector coverage"),
            contents: &coverage_bytes,
            usage: wgpu::BufferUsages::STORAGE,
        })
    });
    let surfaces: Vec<_> = target_bytes
        .iter()
        .map(|(key, _)| {
            context
                .get(*key)
                .map_err(|error| Unsupported(format!("Graphics UI GPU paint {error}")))?
                .ok_or_else(|| Unsupported("Graphics UI GPU target is not resident".into()))
        })
        .collect::<Result<_>>()?;
    let touched = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("EXR2 vector GPU touched-halfword count"),
        contents: &0u32.to_le_bytes(),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    });
    let touched_readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("EXR2 vector GPU touched-halfword readback"),
        size: 4,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    if let Some(coverage_buffer) = &coverage_buffer {
        let paint = kernel()?;
        for ((draw, plan), raster) in draws.iter().zip(&plans).zip(&rasters) {
            if plan.is_empty() || raster.1 == 0 {
                continue;
            }
            let target_index = *target_slots
                .get(&draw.target.0)
                .ok_or_else(|| Unsupported("Graphics UI target lookup failed".into()))?;
            let surface = &surfaces[target_index];
            let image = draw
                .texture
                .as_ref()
                .and_then(|texture| texture_bytes.get(&image_key(texture)))
                .map(Vec::as_slice);
            let params = paint_parameters(draw, plan, raster.0)?;
            let params_bytes = words_as_bytes(&params);
            let params_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("EXR2 vector GPU paint parameters"),
                contents: &params_bytes,
                usage: wgpu::BufferUsages::STORAGE,
            });
            let clip_values: Vec<u32> = plan
                .clip_mask()
                .iter()
                .map(|&inside| u32::from(inside))
                .collect();
            let clip_bytes = words_as_bytes(&clip_values);
            let clip_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("EXR2 vector GPU clip mask"),
                contents: &clip_bytes,
                usage: wgpu::BufferUsages::STORAGE,
            });
            let data = paint_data(draw, image)?;
            let data_bytes = words_as_bytes(&data);
            let data_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("EXR2 vector GPU paint data"),
                contents: &data_bytes,
                usage: wgpu::BufferUsages::STORAGE,
            });
            let source_view = surface.texture().create_view(&Default::default());
            let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("EXR2 vector GPU paint bindings"),
                layout: &paint.pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: params_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: coverage_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: clip_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&source_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: data_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: touched.as_entire_binding(),
                    },
                ],
            });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("EXR2 vector GPU paint"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&paint.pipeline);
                pass.set_bind_group(0, &bindings, &[]);
                pass.dispatch_workgroups(
                    (plan.width as u32).div_ceil(8),
                    (plan.height as u32).div_ceil(8),
                    1,
                );
            }
        }
    }
    encoder.copy_buffer_to_buffer(&touched, 0, &touched_readback, 0, 4);
    let pending = context
        .encode_readbacks(
            &mut encoder,
            &target_bytes.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
        )
        .map_err(|error| Unsupported(format!("Graphics UI GPU readback {error}")))?;
    context.submit(encoder.finish());

    let readbacks = context
        .finish_readbacks_async(pending)
        .await
        .map_err(|error| Unsupported(format!("Graphics UI GPU readback {error}")))?;
    let touched_halfwords = map_buffer_async(&touched_readback, device).await?;
    let touched_halfwords = u32::from_le_bytes(touched_halfwords[..4].try_into().unwrap()) as u64;

    let mut output_by_key = HashMap::new();
    for (key, readback) in readbacks {
        output_by_key.insert(key, Arc::new(readback.bytes));
    }
    let output = target_bytes
        .iter()
        .map(|(key, _)| {
            output_by_key
                .remove(key)
                .map(|bytes| (key.guest_address, bytes))
                .ok_or_else(|| Unsupported("Graphics UI GPU readback omitted a target".into()))
        })
        .collect::<Result<_>>()?;
    Ok((output, touched_halfwords * 2))
}

async fn map_buffer_async(buffer: &wgpu::Buffer, _device: &wgpu::Device) -> Result<Vec<u8>> {
    struct MappingState {
        result: Option<std::result::Result<(), String>>,
        waker: Option<std::task::Waker>,
    }

    let state = Arc::new(std::sync::Mutex::new(MappingState {
        result: None,
        waker: None,
    }));
    let callback_state = Arc::clone(&state);
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            let wake = callback_state.lock().ok().and_then(|mut state| {
                state.result = Some(result.map_err(|error| error.to_string()));
                state.waker.take()
            });
            if let Some(waker) = wake {
                waker.wake();
            }
        });

    #[cfg(not(target_arch = "wasm32"))]
    _device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|error| Unsupported(format!("Graphics UI GPU touched-halfword poll: {error}")))?;

    std::future::poll_fn(|context| {
        let Ok(mut state) = state.lock() else {
            return Poll::Ready(Err(Unsupported(
                "Graphics UI GPU touched-halfword mapping state lock poisoned".into(),
            )));
        };
        if let Some(result) = state.result.take() {
            Poll::Ready(result.map_err(|error| {
                Unsupported(format!("Graphics UI GPU touched-halfword map: {error}"))
            }))
        } else {
            state.waker = Some(context.waker().clone());
            Poll::Pending
        }
    })
    .await?;

    let mapped = buffer
        .slice(..)
        .get_mapped_range()
        .map_err(|error| Unsupported(format!("Graphics UI GPU touched-halfword range: {error}")))?;
    let bytes = mapped.to_vec();
    drop(mapped);
    buffer.unmap();
    Ok(bytes)
}

#[cfg(not(target_arch = "wasm32"))]
struct ThreadWake(std::thread::Thread);

#[cfg(not(target_arch = "wasm32"))]
impl Wake for ThreadWake {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let waker = Arc::new(ThreadWake(std::thread::current())).into();
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => std::thread::park(),
        }
    }
}

fn words_as_bytes(words: &[u32]) -> Vec<u8> {
    // A sized copy vectorizes; collecting a flattened iterator went byte by
    // byte through every pixel of a clip mask.
    let mut bytes = vec![0; words.len() * 4];
    for (chunk, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        chunk.copy_from_slice(&word.to_le_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Inputs;
    use fujimod_emulator_graphics::batch::{ColorTransform, Gradient, Texture};
    use std::rc::Rc;

    struct TestInputs {
        regions: HashMap<u64, Vec<u8>>,
    }

    impl Inputs for TestInputs {
        fn has_reader(&self) -> bool {
            true
        }

        fn has_irq(&self) -> bool {
            true
        }

        fn routed(&self) -> bool {
            true
        }

        fn read(
            &mut self,
            _cpu: i64,
            address: u64,
            length: u64,
        ) -> std::result::Result<Vec<u8>, String> {
            self.regions
                .get(&address)
                .filter(|bytes| bytes.len() as u64 == length)
                .cloned()
                .ok_or_else(|| format!("unexpected test read at {address:#x} for {length} bytes"))
        }

        fn targets(&mut self) -> Result<(usize, i64)> {
            Ok((0, 0))
        }
    }

    fn path(bounds: [f64; 4]) -> Vec<fujimod_emulator_graphics::stream::Geometry> {
        let [left, top, right, bottom] = bounds;
        vec![
            (0x28, 0, vec![left, top]),
            (0x29, 0, vec![right, top]),
            (0x29, 0, vec![right, bottom]),
            (0x29, 0, vec![left, bottom]),
            (0x29, 0, vec![left, top]),
        ]
    }

    fn draw(
        address: u64,
        order: u32,
        bounds: [f64; 4],
        samples: u32,
        blend: u32,
        color: [u8; 4],
    ) -> batch::Draw {
        batch::Draw {
            target: (address, 8, 8, order),
            target_format: batch::TargetFormat::Rgba8,
            sequence: 0,
            matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            geometry: path(bounds),
            samples,
            clips: vec![(0, 0, 8, 8)],
            nonzero: false,
            blend,
            color,
            stroke: false,
            texture: None,
            gradient: None,
            color_transform: None,
            radius: 0.0,
            cap: 0,
            join: 0,
            device_radius: false,
        }
    }

    fn cpu_coverage(draw: &batch::Draw) -> Result<Rc<render::Coverage>> {
        render::coverage(draw).map(Rc::new)
    }

    fn compare_with_cpu(order: u32, format: batch::TargetFormat) {
        let context = match fujimod_emulator_gpu::context() {
            Ok(context) => context,
            Err(error) if error.starts_with("host GPU adapter:") => {
                eprintln!("skipping EXR2 GPU paint test without an adapter: {error}");
                return;
            }
            Err(error) => panic!("EXR2 GPU paint context failed: {error}"),
        };
        assert!(
            context.supports_read_write_r32uint_storage(),
            "the EXR2 paint path requires in-place R32Uint storage support"
        );

        let target_address = 0x175000 + u64::from(order) * 0x1000 + (format as u64) * 0x10000;
        let texture_address = target_address + 0x1000;
        let target: Vec<u8> = (0..8 * 8 * format.bytes_per_pixel())
            .map(|index| (index * 37 + 11) as u8)
            .collect();
        let texture_bytes: Vec<u8> = (0..8 * 8 * 4).map(|index| (index * 19 + 7) as u8).collect();
        let mut draws = vec![
            draw(
                target_address,
                order,
                [0.0, 0.0, 8.0, 8.0],
                1,
                0,
                [19, 79, 137, 211],
            ),
            draw(
                target_address,
                order,
                [1.25, 0.7, 6.6, 6.1],
                4,
                1,
                [223, 57, 91, 149],
            ),
        ];
        let mut gradient_draw = draw(
            target_address,
            order,
            [0.4, 1.2, 7.6, 7.1],
            2,
            1,
            [0, 0, 0, 0],
        );
        gradient_draw.gradient = Some(Gradient {
            coefficients: (0.047, 0.11, 0.029, 0.17),
            radial: None,
            colors: (0..128)
                .map(|index| {
                    [
                        (index * 17 % 256) as u8,
                        (index * 41 % 256) as u8,
                        (255 - index * 13 % 256) as u8,
                        (64 + index * 7 % 192) as u8,
                    ]
                })
                .collect(),
            spread: 1,
            premultiplied: false,
        });
        gradient_draw.color_transform = Some(ColorTransform {
            scale: [0.875, 1.125, 0.75, 1.0],
            bias: [0.03125, 0.0, 0.015625, -0.015625],
        });
        let mut texture_draw = draw(
            target_address,
            order,
            [2.1, 0.3, 7.4, 5.8],
            4,
            0,
            [0, 0, 0, 0],
        );
        texture_draw.texture = Some(Texture {
            source: texture_address,
            width: 8,
            height: 8,
            valid_width: 7,
            valid_height: 6,
            matrix: [1.0, 0.0, 0.25, 0.0, 1.0, -0.5],
            premultiplied: false,
        });
        draws.extend([gradient_draw, texture_draw]);
        for draw in &mut draws {
            draw.target_format = format;
        }

        let mut host = TestInputs {
            regions: HashMap::from([
                (target_address, target.clone()),
                (texture_address, texture_bytes.clone()),
            ]),
        };
        let actual = render(&draws, 0, &mut host).expect("GPU paint should render");
        let repeated = render(&draws, 0, &mut host).expect("repeated GPU paint should render");
        assert_eq!(actual, repeated);

        // The CPU fallback must reproduce the same host adapter's pixels
        // bit for bit, so a headless host matches a GPU host.
        let cpu = render_cpu_batch(
            &draws,
            &HashMap::from([
                (target_address, target.clone()),
                (texture_address, texture_bytes.clone()),
            ]),
        );
        assert_eq!(cpu.1, actual.1, "CPU touched bytes for order {order}");
        assert_eq!(cpu.0[0].0, actual.0[0].0);
        assert_eq!(
            cpu.0[0].1.as_slice(),
            actual.0[0].1.as_slice(),
            "CPU fallback differed from the GPU kernel for order {order}"
        );

        let targets = HashMap::from([(target_address, target)]);
        let textures = HashMap::from([((texture_address, 8, 8), texture_bytes)]);
        let mut coverage = cpu_coverage;
        let (expected, expected_touched) =
            super::render::render(&draws, &targets, &textures, &mut coverage)
                .expect("CPU paint reference should render");
        assert_eq!(actual.1, expected_touched);
        assert_eq!(actual.0[0].0, expected[0].0);
        if actual.0[0].1.as_slice() != expected[0].1.as_slice() {
            let differences: Vec<_> = actual.0[0]
                .1
                .as_chunks::<4>()
                .0
                .iter()
                .zip(expected[0].1.as_chunks::<4>().0)
                .enumerate()
                .filter(|(_, (actual, expected))| actual != expected)
                .take(8)
                .map(|(index, (actual, expected))| (index, actual.to_vec(), expected.to_vec()))
                .collect();
            panic!("paint output differed for order {order}: {differences:?}");
        }
    }

    #[test]
    fn repeated_coverage_matches_gpu_reference_and_covered_bytes() {
        use fujimod_emulator_gpu::{
            CoverageEdge, CoverageKernel, CoverageRequest, EdgeCoordinates, FillRule, SampleGrid,
        };

        let context = match fujimod_emulator_gpu::context() {
            Ok(context) => context,
            Err(error) if error.starts_with("host GPU adapter:") => {
                eprintln!("skipping EXR2 GPU paint test without an adapter: {error}");
                return;
            }
            Err(error) => panic!("EXR2 GPU paint context failed: {error}"),
        };
        let shape = draw(
            0x190000,
            0,
            [1.25, 0.75, 6.5, 6.0],
            4,
            0,
            [19, 79, 137, 211],
        );
        let plan = render::coverage_plan(&shape).unwrap();
        let reference = render::fill_counts(
            &plan.edges,
            plan.nonzero,
            plan.x0,
            plan.y0,
            i64::from(plan.samples),
            plan.width,
            plan.height,
        )
        .unwrap();
        let expected: Vec<u32> = reference.iter().copied().map(u32::from).collect();
        let edges: Vec<_> = plan
            .edges
            .iter()
            .map(|&(a, b)| CoverageEdge::from_f64([a.0, a.1], [b.0, b.1]))
            .collect();
        let request = CoverageRequest {
            bounds: plan.bounds(),
            edges: &edges,
            edge_coordinates: EdgeCoordinates::FloatPixel,
            fill_rule: FillRule::EvenOdd,
            sample_grid: SampleGrid::FourByFour,
            stroke_radius: None,
        };
        let kernel = CoverageKernel::new(context);
        for _ in 0..3 {
            let gpu = kernel.coverage_batch(context, &[request]).unwrap();
            assert_eq!(gpu, vec![expected.clone()]);
        }

        // Multiple draws exercise the same covered-byte count used for the
        // vector device's guest-visible completion deadline.
        let draws = vec![shape; 32];
        let mut host = TestInputs {
            regions: HashMap::from([(0x190000, vec![0; 8 * 8 * 4])]),
        };
        let covered_pixels = reference
            .iter()
            .zip(plan.clip_mask())
            .filter(|(count, inside)| **count != 0 && **inside)
            .count() as u64;
        assert!(covered_pixels > 0);
        let expected_bytes = covered_pixels * 4 * draws.len() as u64;
        let first = render(&draws, 0, &mut host).unwrap();
        assert_eq!(first.1, expected_bytes);
        for _ in 0..2 {
            let repeated = render(&draws, 0, &mut host).unwrap();
            assert_eq!(repeated.1, expected_bytes);
            assert_eq!(repeated, first);
        }
    }

    #[test]
    fn rgba8_src_src_over_texture_and_linear_ramp_match_cpu_reference() {
        compare_with_cpu(0, batch::TargetFormat::Rgba8);
        compare_with_cpu(1, batch::TargetFormat::Rgba8);
    }
    #[test]
    fn rgba4444_src_src_over_texture_and_linear_ramp_match_cpu_reference() {
        compare_with_cpu(0, batch::TargetFormat::Rgba4444);
        compare_with_cpu(1, batch::TargetFormat::Rgba4444);
    }

    #[test]
    fn packed_target_shader_and_parameters_validate() {
        let module = wgpu::naga::front::wgsl::parse_str(include_str!("ui_paint.wgsl")).unwrap();
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap();
        let mut draw = draw(0x123400, 0, [0., 0., 8., 8.], 1, 0, [1, 2, 3, 4]);
        for format in [batch::TargetFormat::Rgba8, batch::TargetFormat::Rgba4444] {
            draw.target_format = format;
            let plan = render::coverage_plan(&draw).unwrap();
            let params = paint_parameters(&draw, &plan, 0).unwrap();
            assert_eq!(params.len(), 41);
            assert_eq!(params[40], format as u32);
        }
    }
    #[test]
    fn rgba4444_and_rgba8_targets_share_a_batch_with_exact_byte_counts() {
        let mut packed = draw(
            0x1c0000,
            0,
            [0., 0., 8., 8.],
            1,
            0,
            [0x12, 0x34, 0x56, 0x78],
        );
        packed.target_format = batch::TargetFormat::Rgba4444;
        let full = draw(
            0x1c1000,
            0,
            [0., 0., 8., 8.],
            1,
            0,
            [0x12, 0x34, 0x56, 0x78],
        );
        let mut host = TestInputs {
            regions: HashMap::from([(0x1c0000, vec![0xac; 128]), (0x1c1000, vec![0xac; 256])]),
        };
        let (output, touched) = render(&[packed, full], 0, &mut host).unwrap();
        assert_eq!(touched, 128 + 256);
        assert_eq!(output[0].0, 0x1c0000);
        assert_eq!(output[0].1.as_slice(), [0x57, 0x13].repeat(64));
        assert_eq!(output[1].0, 0x1c1000);
        assert_eq!(output[1].1.as_slice(), [0x78, 0x56, 0x34, 0x12].repeat(64));
    }

    /// Paint the same batch through the shader-mirroring CPU backend.
    fn render_cpu_batch(draws: &[batch::Draw], regions: &HashMap<u64, Vec<u8>>) -> RenderedBatch {
        let mut host = TestInputs {
            regions: regions.clone(),
        };
        let snapshots = snapshots(draws, 0, &mut host).expect("CPU paint snapshots should read");
        render_cpu(draws, snapshots).expect("CPU paint should render")
    }

    fn reference_batch(
        draws: &[batch::Draw],
        targets: &HashMap<u64, Vec<u8>>,
        textures: &HashMap<(u64, u32, u32), Vec<u8>>,
    ) -> RenderedBatch {
        let mut coverage = cpu_coverage;
        let (output, touched) = super::render::render(draws, targets, textures, &mut coverage)
            .expect("CPU paint reference should render");
        let output = output
            .into_iter()
            .map(|(address, bytes)| (address, Arc::new(bytes)))
            .collect();
        (output, touched)
    }

    #[test]
    fn cpu_backend_paints_its_own_linear_ramp_and_radial_ramp() {
        let address = 0x1d0000;
        let mut gradient_draw = draw(address, 0, [0., 0., 8., 8.], 1, 0, [0, 0, 0, 0]);
        gradient_draw.gradient = Some(Gradient {
            coefficients: (0.125, 0.0, 0.0, 0.0),
            radial: None,
            colors: (0..128)
                .map(|index| [index as u8, 255 - index as u8, 64, 255])
                .collect(),
            spread: 0,
            premultiplied: false,
        });
        let mut radial_draw = draw(address + 0x10000, 0, [0., 0., 8., 8.], 2, 1, [0, 0, 0, 0]);
        radial_draw.gradient = Some(Gradient {
            coefficients: (0.08, -0.32, 0.08, -0.32),
            radial: Some(batch::RadialGradient {
                quadratics: [1.0, 1.0],
                zero_x: false,
                zero_y: false,
                negative_denominator: false,
            }),
            colors: (0..128)
                .map(|index| [255, index as u8, 255 - index as u8, 200])
                .collect(),
            spread: 2,
            premultiplied: true,
        });
        radial_draw.color_transform = Some(ColorTransform {
            scale: [1.0, 0.5, 1.0, 1.0],
            bias: [0.0, 0.125, 0.0, 0.0],
        });
        let regions = HashMap::from([
            (address, vec![0; 8 * 8 * 4]),
            (address + 0x10000, vec![0; 8 * 8 * 4]),
        ]);
        let draws = [gradient_draw, radial_draw];
        let (output, touched) = render_cpu_batch(&draws, &regions);
        assert_eq!(touched, 2 * 8 * 8 * 4);
        assert_eq!(output.len(), 2);
        assert_eq!(output[0].1.as_slice(), output[0].1.as_slice());
        let distinct: std::collections::HashSet<_> = output[0]
            .1
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel.to_vec())
            .collect();
        assert!(distinct.len() > 2, "linear ramp should vary across pixels");
    }

    #[test]
    fn cpu_backend_matches_the_reference_for_src_and_src_over() {
        for format in [batch::TargetFormat::Rgba8, batch::TargetFormat::Rgba4444] {
            for blend in [0u32, 1] {
                let address = 0x1e0000 + u64::from(blend) * 0x20000 + format as u64 * 0x10000;
                let mut solid = draw(
                    address,
                    0,
                    [0.5, 0.25, 7.5, 6.75],
                    4,
                    blend,
                    [19, 79, 137, 211],
                );
                solid.target_format = format;
                let mut over = draw(
                    address,
                    0,
                    [1.25, 0.7, 6.6, 6.1],
                    2,
                    blend,
                    [223, 57, 91, 149],
                );
                over.target_format = format;
                let bytes = 8 * 8 * format.bytes_per_pixel() as usize;
                let target: Vec<u8> = (0..bytes).map(|index| (index * 37 + 11) as u8).collect();
                let draws = [solid, over];
                let regions = HashMap::from([(address, target.clone())]);
                let actual = render_cpu_batch(&draws, &regions);
                let expected =
                    reference_batch(&draws, &HashMap::from([(address, target)]), &HashMap::new());
                assert_eq!(actual.1, expected.1);
                assert_eq!(actual.0[0].1.as_slice(), expected.0[0].1.as_slice());
            }
        }
    }

    #[test]
    fn cpu_backend_matches_the_reference_for_texture_and_gradients() {
        for format in [batch::TargetFormat::Rgba8, batch::TargetFormat::Rgba4444] {
            let address = 0x200000 + format as u64 * 0x10000;
            let texture_address = address + 0x1000;
            let bytes = 8 * 8 * format.bytes_per_pixel() as usize;
            let target: Vec<u8> = (0..bytes).map(|index| (index * 37 + 11) as u8).collect();
            let texture_bytes: Vec<u8> =
                (0..8 * 8 * 4).map(|index| (index * 19 + 7) as u8).collect();
            let mut linear = draw(address, 1, [0.4, 1.2, 7.6, 7.1], 2, 1, [0, 0, 0, 0]);
            linear.gradient = Some(Gradient {
                coefficients: (0.047, 0.11, 0.029, 0.17),
                radial: None,
                colors: (0..128)
                    .map(|index| {
                        [
                            (index * 17 % 256) as u8,
                            (index * 41 % 256) as u8,
                            (255 - index * 13 % 256) as u8,
                            (64 + index * 7 % 192) as u8,
                        ]
                    })
                    .collect(),
                spread: 1,
                premultiplied: false,
            });
            linear.color_transform = Some(ColorTransform {
                scale: [0.875, 1.125, 0.75, 1.0],
                bias: [0.03125, 0.0, 0.015625, -0.015625],
            });
            let mut sampled = draw(address, 1, [2.1, 0.3, 7.4, 5.8], 4, 0, [0, 0, 0, 0]);
            sampled.texture = Some(Texture {
                source: texture_address,
                width: 8,
                height: 8,
                valid_width: 7,
                valid_height: 6,
                matrix: [1.0, 0.0, 0.25, 0.0, 1.0, -0.5],
                premultiplied: false,
            });
            for draw in [&mut linear, &mut sampled] {
                draw.target_format = format;
            }
            let draws = [linear, sampled];
            let regions = HashMap::from([
                (address, target.clone()),
                (texture_address, texture_bytes.clone()),
            ]);
            let actual = render_cpu_batch(&draws, &regions);
            let expected = reference_batch(
                &draws,
                &HashMap::from([(address, target)]),
                &HashMap::from([((texture_address, 8, 8), texture_bytes)]),
            );
            assert_eq!(actual.1, expected.1);
            assert_eq!(actual.0[0].1.as_slice(), expected.0[0].1.as_slice());
        }
    }

    #[test]
    fn missing_host_adapter_selects_the_cpu_backend() {
        let unavailable = KernelError::Unavailable("host GPU adapter: No suitable adapter".into());
        assert_eq!(
            select_backend(false, Err(&unavailable)).unwrap(),
            PaintBackend::Cpu
        );
        assert_eq!(
            select_backend(false, Ok(())).unwrap(),
            PaintBackend::HostGpu
        );
        assert_eq!(select_backend(true, Ok(())).unwrap(), PaintBackend::Cpu);
        let failed = KernelError::Failed("host GPU device: lost".into());
        let error = select_backend(false, Err(&failed)).unwrap_err();
        assert!(matches!(error, Unsupported(message) if message.contains("host GPU device: lost")));
        assert!(cpu_requested_from(Some("1")));
        assert!(!cpu_requested_from(Some("0")));
        assert!(!cpu_requested_from(None));
    }

    /// A gradient whose parameters vary with the case index, so the matrix
    /// covers every shader branch of the ramp.
    fn gradient_case(index: u32) -> Gradient {
        let radial = match index % 8 {
            0 => None,
            flags => Some(batch::RadialGradient {
                quadratics: [0.75, 1.5],
                zero_x: flags & 1 != 0,
                zero_y: flags & 2 != 0,
                negative_denominator: flags & 4 != 0,
            }),
        };
        Gradient {
            coefficients: (0.0625, 0.109375, 0.046875, -0.15625),
            radial,
            colors: (0..128)
                .map(|i: usize| {
                    [
                        (i.wrapping_mul(13).wrapping_add(index as usize * 7)) as u8,
                        (255u8).wrapping_sub((i * 5) as u8),
                        (i.wrapping_mul(29).wrapping_add(3)) as u8,
                        (32 + i.wrapping_mul(3) % 224) as u8,
                    ]
                })
                .collect(),
            spread: index % 3,
            premultiplied: index % 2 == 1,
        }
    }

    #[test]
    fn cpu_backend_covers_every_shader_operation_bit_for_bit() {
        let texture_bytes: Vec<u8> = (0..8 * 8 * 4).map(|index| (index * 23 + 5) as u8).collect();
        let mut cases = 0u32;
        for format in [batch::TargetFormat::Rgba8, batch::TargetFormat::Rgba4444] {
            for order in [0u32, 1, 2, 5] {
                for blend in [0u32, 1] {
                    for index in 0..12u32 {
                        let address = 0x300000 + u64::from(index) * 0x10000;
                        let texture_address = address + 0x1000;
                        let bytes = 8 * 8 * format.bytes_per_pixel() as usize;
                        let target: Vec<u8> = (0..bytes)
                            .map(|i| (i * 41 + 17 + index as usize) as u8)
                            .collect();
                        let mut ramp = draw(
                            address,
                            order,
                            [0.3, 0.6, 7.4, 6.9],
                            [1u32, 2, 4][index as usize % 3],
                            blend,
                            [0, 0, 0, 0],
                        );
                        ramp.gradient = Some(gradient_case(index));
                        if index % 3 == 0 {
                            ramp.color_transform = Some(ColorTransform {
                                scale: [0.9375, 1.0625, 0.8125, 1.0],
                                bias: [0.015625, 0.0, 0.03125, -0.0078125],
                            });
                        }
                        let mut sampled =
                            draw(address, order, [1.1, 2.2, 6.8, 7.3], 4, blend, [0, 0, 0, 0]);
                        sampled.texture = Some(Texture {
                            source: texture_address,
                            width: 8,
                            height: 8,
                            valid_width: 6,
                            valid_height: 7,
                            matrix: [1.0, 0.125, 0.25, 0.0, 0.875, -0.5],
                            premultiplied: false,
                        });
                        let mut solid = draw(
                            address,
                            order,
                            [2.5, 1.5, 7.9, 7.6],
                            2,
                            blend,
                            [31, 67, 103, 139],
                        );
                        if index % 4 == 0 {
                            solid.color = [31, 67, 103, 255];
                        }
                        for draw in [&mut ramp, &mut sampled, &mut solid] {
                            draw.target_format = format;
                        }
                        let draws = [ramp, sampled, solid];
                        let regions = HashMap::from([
                            (address, target.clone()),
                            (texture_address, texture_bytes.clone()),
                        ]);
                        let actual = render_cpu_batch(&draws, &regions);
                        let expected = reference_batch(
                            &draws,
                            &HashMap::from([(address, target)]),
                            &HashMap::from([((texture_address, 8, 8), texture_bytes.clone())]),
                        );
                        assert_eq!(actual.1, expected.1, "touched bytes for case {index}");
                        assert_eq!(
                            actual.0[0].1.as_slice(),
                            expected.0[0].1.as_slice(),
                            "pixels for format {format:?} order {order} blend {blend} case {index}"
                        );
                        cases += 1;
                    }
                }
            }
        }
        assert_eq!(cases, 2 * 4 * 2 * 12);
    }

    #[test]
    fn cpu_texture_sampling_and_target_offsets_use_the_shader_morton_layout() {
        // The paint kernel addresses textures and scratch targets only in the
        // catalog's 8x8 Morton layout, so mirroring `morton_index` and
        // `render::morton` bit for bit covers both image sampling and writes.
        for width in [8u32, 16, 24] {
            for y in 0..8u32 {
                for x in 0..8u32 {
                    assert_eq!(
                        morton_index(width, x, y) as usize,
                        render::morton(width as usize, x as usize, y as usize),
                        "morton index for {width}x{x},{y}"
                    );
                }
            }
        }
    }

    #[test]
    fn cpu_backend_keeps_the_destination_for_a_transparent_src_over() {
        // A fully transparent source with SRC_OVER leaves every destination
        // byte unchanged, yet the shader still counts each covered pixel.
        let address = 0x500000;
        let bytes = 8 * 8 * 4;
        let target: Vec<u8> = (0..bytes).map(|index| (index * 29 + 7) as u8).collect();
        let transparent = draw(address, 0, [0., 0., 8., 8.], 1, 1, [9, 8, 7, 0]);
        let regions = HashMap::from([(address, target.clone())]);
        let draws = [transparent];
        let (output, touched) = render_cpu_batch(&draws, &regions);
        assert_eq!(touched, bytes as u64);
        assert_eq!(output[0].1.as_slice(), target.as_slice());
        let expected =
            reference_batch(&draws, &HashMap::from([(address, target)]), &HashMap::new());
        assert_eq!(expected.1, touched);
        assert_eq!(output[0].1.as_slice(), expected.0[0].1.as_slice());
    }

    #[test]
    fn cpu_backend_writes_every_texture_texel_through_the_morton_sampler() {
        // An identity texture matrix over an 8x8 target must sample all 64
        // Morton texels and write all 64 Morton target pixels exactly once.
        // Each source texel is unique and opaque, so the result is a
        // permutation of the source words under the shader's channel packing.
        let address = 0x400000;
        let texture_address = address + 0x1000;
        // The sampler reads the word's low byte as alpha, so keep it opaque and
        // make the other three channels unique per texel.
        let texture_bytes: Vec<u8> = (0..8 * 8)
            .flat_map(|texel: u8| [255, texel, 255 - texel, texel.wrapping_mul(2)])
            .collect();
        let mut sampled = draw(address, 0, [0., 0., 8., 8.], 1, 0, [0, 0, 0, 0]);
        sampled.texture = Some(Texture {
            source: texture_address,
            width: 8,
            height: 8,
            valid_width: 8,
            valid_height: 8,
            matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            premultiplied: false,
        });
        let regions = HashMap::from([
            (address, vec![0; 8 * 8 * 4]),
            (texture_address, texture_bytes.clone()),
        ]);
        let (output, touched) = render_cpu_batch(&[sampled], &regions);
        assert_eq!(touched, 8 * 8 * 4);
        // With `order == 0` the shader writes RGBA as the little-endian word
        // A,B,G,R, so an identity sample stores the source texel unchanged.
        let mut stored: Vec<[u8; 4]> = output[0].1.as_chunks::<4>().0.to_vec();
        let mut sources: Vec<[u8; 4]> = texture_bytes.as_chunks::<4>().0.to_vec();
        stored.sort_unstable();
        sources.sort_unstable();
        assert_eq!(stored, sources, "every texel must appear exactly once");
    }

    #[test]
    fn premultiplied_texture_draws_straight_with_src() {
        // Texture control bit 5: a premultiplied texel drawn with SRC into a
        // straight target stores its straight color. Both CPU paths agree.
        let address = 0x400000;
        let texture_address = address + 0x1000;
        let texture_bytes: Vec<u8> = (0..8 * 8u32)
            .flat_map(|texel| {
                let alpha = (texel * 4) as u8;
                let color = |scale: u32| (texel * 4 * scale / 4) as u8;
                [alpha, color(1), color(2), color(3)]
            })
            .collect();
        let mut sampled = draw(address, 0, [0., 0., 8., 8.], 1, 0, [0, 0, 0, 0]);
        sampled.texture = Some(Texture {
            source: texture_address,
            width: 8,
            height: 8,
            valid_width: 8,
            valid_height: 8,
            matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            premultiplied: true,
        });
        let regions = HashMap::from([
            (address, vec![0; 8 * 8 * 4]),
            (texture_address, texture_bytes.clone()),
        ]);
        let draws = [sampled];
        let (output, _) = render_cpu_batch(&draws, &regions);
        let expected = reference_batch(
            &draws,
            &HashMap::from([(address, vec![0; 8 * 8 * 4])]),
            &HashMap::from([((texture_address, 8, 8), texture_bytes.clone())]),
        );
        assert_eq!(output[0].1.as_slice(), expected.0[0].1.as_slice());
        // A texel of alpha 128 and red 64 (premultiplied) stores red 128.
        let mut found = false;
        for (word, source) in output[0]
            .1
            .as_chunks::<4>()
            .0
            .iter()
            .zip(texture_bytes.as_chunks::<4>().0)
        {
            let alpha = source[0] as f64;
            assert_eq!(word[0], source[0]);
            for channel in 1..4 {
                let straight = if alpha == 0.0 {
                    0.0
                } else {
                    (source[channel] as f64 * 255.0 / alpha).min(255.0)
                };
                assert!(
                    (word[channel] as f64 - straight).abs() <= 1.0,
                    "{word:?} {source:?}"
                );
            }
            found |= alpha > 0.0 && word[3] > source[3];
        }
        assert!(found, "some texel must brighten when straightened");
    }
}
