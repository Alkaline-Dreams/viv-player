//! Draws the moving background of the Lyrics view on the graphics card.
//!
//! GPUI has no way to run a shader of our own, so this has its own small
//! Direct3D device: it draws into an image no one sees and copies that back.
//! The shaders are compiled along with the app, by build.rs.

use anyhow::{Context as _, Result};
use image::RgbaImage;
use windows::Win32::{
    Foundation::HMODULE,
    Graphics::{
        Direct3D::{
            D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
        },
        Direct3D11::*,
        Dxgi::Common::{
            DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_SAMPLE_DESC,
        },
    },
};

use super::backdrop::{LIGHTS, Lab, Motion, RIPPLES, SOFTNESS, SPOTS, Scene, night};
use crate::audio::spectrum::BANDS;

/// swirl.hlsl and visuals.hlsl, compiled. `PIXEL` draws the background, and
/// `FINISH` sharpens it into the image that is copied back.
const VERTEX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/vertex.cso"));
const PIXEL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pixel.cso"));
const FINISH: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/finish.cso"));

/// What the shader is told for each image. Matches `Params` in swirl.hlsl.
#[repr(C)]
struct Params {
    spots: [[f32; 4]; SPOTS],
    glows: [[f32; 4]; SPOTS],
    places: [[f32; 4]; SPOTS],
    slants: [[f32; 4]; RIPPLES],
    phases: [[f32; 4]; RIPPLES],
    bands: [[f32; 4]; BANDS],
    lights: [[f32; 4]; LIGHTS],
    clocks: [[f32; 4]; BANDS],
    night: [f32; 4],
    aspect: f32,
    softness: f32,
    sheen: f32,
    style_mix: f32,
    pixels: [f32; 2],
    style_from: i32,
    style: i32,
    stretch: [f32; 2],
    unused: [f32; 2],
}

pub struct GpuSwirl {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    params: ID3D11Buffer,
    pixel: ID3D11PixelShader,
    finish: ID3D11PixelShader,
    target: Option<Target>,
}

/// What the shaders draw into, and a copy the processor can read.
struct Target {
    /// The background, before it is sharpened. Finer than 8 bits, so that
    /// sharpening doesn't bring out steps, yet no bigger.
    first: ID3D11RenderTargetView,
    first_read: ID3D11ShaderResourceView,
    last: ID3D11RenderTargetView,
    drawn: ID3D11Texture2D,
    readable: ID3D11Texture2D,
    width: u32,
    height: u32,
}

impl GpuSwirl {
    /// Takes a moment, so call this off the main thread.
    pub fn new() -> Result<Self> {
        Self::with_driver(D3D_DRIVER_TYPE_HARDWARE)
    }

    fn with_driver(driver: D3D_DRIVER_TYPE) -> Result<Self> {
        let (mut device, mut context) = (None, None);
        // SAFETY: plain Direct3D calls. The pointers are to locals that
        // outlive each call, and everything stays on this one thread.
        unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_SINGLETHREADED,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device: ID3D11Device = device.context("no graphics device")?;
            let context: ID3D11DeviceContext = context.context("no graphics device")?;

            let (mut vertex, mut pixel, mut finish) = (None, None, None);
            device.CreateVertexShader(VERTEX, None, Some(&mut vertex))?;
            device.CreatePixelShader(PIXEL, None, Some(&mut pixel))?;
            device.CreatePixelShader(FINISH, None, Some(&mut finish))?;

            let mut params = None;
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<Params>() as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            device.CreateBuffer(&desc, None, Some(&mut params))?;
            let params: ID3D11Buffer = params.context("no buffer")?;

            // Nothing else uses this device, so it can all stay set.
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(vertex.as_ref(), None);
            context.PSSetConstantBuffers(0, Some(&[Some(params.clone())]));

            Ok(Self {
                device,
                context,
                params,
                pixel: pixel.context("no shader")?,
                finish: finish.context("no shader")?,
                target: None,
            })
        }
    }

    /// Free the images it draws into, keeping the device ready for more.
    pub fn rest(&mut self) {
        self.target = None;
        // SAFETY: unbinds any lingering pipeline references and flushes deferred frees.
        unsafe {
            self.context.OMSetRenderTargets(None, None);
            self.context.Flush();
        }
    }

    /// Make the images to draw into, and draw there from now on.
    fn make_target(&self, (width, height): (u32, u32)) -> Result<Target> {
        // SAFETY: as in `with_driver`.
        unsafe {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                // What GPUI wants, so the copy can go straight to it.
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            let mut target = None;
            self.device
                .CreateTexture2D(&desc, None, Some(&mut target))?;
            let drawn: ID3D11Texture2D = target.context("no image")?;
            let desc = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..desc
            };
            let mut readable = None;
            self.device
                .CreateTexture2D(&desc, None, Some(&mut readable))?;
            let readable = readable.context("no image")?;

            let mut last = None;
            self.device
                .CreateRenderTargetView(&drawn, None, Some(&mut last))?;

            let desc = D3D11_TEXTURE2D_DESC {
                Format: DXGI_FORMAT_R10G10B10A2_UNORM,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                ..desc
            };
            let mut first = None;
            self.device.CreateTexture2D(&desc, None, Some(&mut first))?;
            let first: ID3D11Texture2D = first.context("no image")?;
            let (mut first_view, mut first_read) = (None, None);
            self.device
                .CreateRenderTargetView(&first, None, Some(&mut first_view))?;
            self.device
                .CreateShaderResourceView(&first, None, Some(&mut first_read))?;

            self.context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: width as f32,
                Height: height as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            Ok(Target {
                first: first_view.context("no image")?,
                first_read: first_read.context("no image")?,
                last: last.context("no image")?,
                drawn,
                readable,
                width,
                height,
            })
        }
    }

    /// Draw one image and wait for it. The pixels are blue first, for GPUI.
    /// `sheen` is how strongly the liquid catches the light, from 0.
    pub fn draw(
        &mut self,
        size: (u32, u32),
        spots: &[Lab; SPOTS],
        motion: &Motion,
        scene: &Scene,
        sheen: f32,
    ) -> Result<RgbaImage> {
        let target = match self.target.take() {
            Some(target) if (target.width, target.height) == size => target,
            // The old images are freed before the new ones are made.
            _ => self.make_target(size)?,
        };
        let target = self.target.insert(target);
        let dark = night(spots);
        let params = Params {
            spots: spots.map(|c| [c.l, c.a, c.b, 0.]),
            glows: spots.map(glow_linear),
            places: motion.places.map(|(x, y)| [x, y, 0., 0.]),
            slants: motion.ripples.map(|r| [r.sin, r.cos, r.tight, r.push]),
            phases: motion.ripples.map(|r| [r.across, r.down, 0., 0.]),
            bands: scene.bands.map(|level| [level, 0., 0., 0.]),
            lights: motion.lights,
            clocks: motion.clocks.map(|clock| [clock, 0., 0., 0.]),
            night: [dark.l, dark.a, dark.b, 0.],
            aspect: motion.aspect,
            softness: SOFTNESS,
            sheen,
            style_mix: scene.mix,
            pixels: [target.width as f32, target.height as f32],
            style_from: scene.from.map_or(-1, |style| style as i32),
            style: scene.style as i32,
            stretch: scene.stretch,
            unused: [0.; 2],
        };
        let row = target.width as usize * 4;
        let total = row * target.height as usize;
        let mut pixels = Vec::with_capacity(total);
        // SAFETY: `params` is as big as the buffer it fills. While mapped, the
        // image has `height` rows, `RowPitch` apart, of at least `row` bytes.
        unsafe {
            let source = (&raw const params).cast();
            self.context
                .UpdateSubresource(&self.params, 0, None, source, 0, 0);
            // Draw the background, then sharpen it into the image to copy.
            let context = &self.context;
            context.OMSetRenderTargets(Some(&[Some(target.first.clone())]), None);
            context.PSSetShader(&self.pixel, None);
            context.Draw(3, 0);
            context.OMSetRenderTargets(Some(&[Some(target.last.clone())]), None);
            context.PSSetShaderResources(0, Some(&[Some(target.first_read.clone())]));
            context.PSSetShader(&self.finish, None);
            context.Draw(3, 0);
            // It can't be read from while it's drawn into next time, and
            // unbinding the RTV lets `rest()` / resize free GPU memory at once.
            context.PSSetShaderResources(0, Some(&[None]));
            context.OMSetRenderTargets(None, None);
            self.context.CopyResource(&target.readable, &target.drawn);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&target.readable, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            if mapped.RowPitch as usize == row {
                pixels.extend_from_slice(std::slice::from_raw_parts(
                    mapped.pData.cast::<u8>(),
                    total,
                ));
            } else {
                for y in 0..target.height as usize {
                    let from = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                    pixels.extend_from_slice(std::slice::from_raw_parts(from, row));
                }
            }
            self.context.Unmap(&target.readable, 0);
        }
        RgbaImage::from_raw(target.width, target.height, pixels).context("wrong image size")
    }
}

/// Precompute a cover spot's linear RGB light color (matches `glow()` in HLSL)
/// once per frame on CPU instead of hundreds of times per pixel in the shader.
fn glow_linear(lab: Lab) -> [f32; 4] {
    let l = 0.56 + 0.24 * lab.l;
    let scale = (l / lab.l.max(0.1)).min(1.7);
    let mut a = lab.a * scale;
    let mut b = lab.b * scale;
    let clamp = (0.17 / a.hypot(b).max(1e-4)).min(1.0);
    a *= clamp;
    b *= clamp;
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    [
        (4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3).max(0.0),
        (-1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_4 * s3).max(0.0),
        (-0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3).max(0.0),
        0.0,
    ]
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;

    use super::{super::backdrop::*, *};
    use crate::settings::BackgroundStyle;

    const LIQUID: Scene = Scene::only(BackgroundStyle::Liquid, [0.; BANDS]);

    #[test]
    fn draws_the_same_as_without_a_graphics_card() {
        let spots = LyricsBackdrop::from_accent(0xf06292).spots;
        // Windows' own software driver, so this runs on any computer.
        let mut gpu = GpuSwirl::with_driver(D3D_DRIVER_TYPE_WARP).unwrap();
        for (t, aspect) in [(3., 1.6), (500., 0.8), (90_000., 2.4)] {
            let motion = Motion::at(t, aspect);
            let a = gpu
                .draw((FIELD_W, FIELD_H), &spots, &motion, &LIQUID, 0.)
                .unwrap();
            let b = draw_swirl(&spots, &motion);
            for (a, b) in a.as_raw().iter().zip(b.as_raw()) {
                assert!(a.abs_diff(*b) <= 2, "{a} and {b} at {t}");
            }
        }
    }

    #[test]
    fn sheen_keeps_colors_dark_enough_for_white_lyrics() {
        let white = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            64,
            64,
            image::Rgb([255; 3]),
        ));
        let spots = LyricsBackdrop::from_image(&white, 1).spots;
        let mut gpu = GpuSwirl::with_driver(D3D_DRIVER_TYPE_WARP).unwrap();
        let image = gpu
            .draw(
                (FIELD_W, FIELD_H),
                &spots,
                &Motion::at(3., 1.6),
                &LIQUID,
                SHEEN,
            )
            .unwrap();
        let brightest = image.pixels().map(|p| p[1]).max().unwrap();
        assert!((90..160).contains(&brightest), "{brightest}");
    }

    #[test]
    fn draws_at_any_size() {
        let spots = LyricsBackdrop::from_accent(0xf06292).spots;
        let mut gpu = GpuSwirl::with_driver(D3D_DRIVER_TYPE_WARP).unwrap();
        for size in [(64, 40), (333, 217), (64, 40)] {
            let image = gpu
                .draw(size, &spots, &Motion::at(3., 1.6), &LIQUID, SHEEN)
                .unwrap();
            assert_eq!(image.dimensions(), size);
            let corner = image.get_pixel(size.0 - 1, size.1 - 1);
            assert!(corner.0[..3].iter().any(|c| *c > 10), "{corner:?}");
        }
    }

    #[test]
    fn sheen_is_continuous_when_phases_wrap_mod_tau() {
        let spots = LyricsBackdrop::from_accent(0x4fc3f7).spots;
        let mut gpu = GpuSwirl::with_driver(D3D_DRIVER_TYPE_WARP).unwrap();
        let mut before = Motion::at(10., 1.6);
        let mut after = Motion::at(10., 1.6);
        for r in &mut before.ripples {
            r.across = std::f32::consts::TAU - 1e-4;
            r.down = std::f32::consts::TAU - 1e-4;
        }
        for r in &mut after.ripples {
            r.across = 1e-4;
            r.down = 1e-4;
        }
        let a = gpu.draw((64, 40), &spots, &before, &LIQUID, SHEEN).unwrap();
        let b = gpu.draw((64, 40), &spots, &after, &LIQUID, SHEEN).unwrap();
        let max_diff = a
            .as_raw()
            .iter()
            .zip(b.as_raw())
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap();
        assert!(max_diff <= 2, "phase wrap caused jump of {max_diff}");
    }

    #[test]
    fn every_style_moves_with_the_music_and_leaves_lyrics_readable() {
        let white = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            64,
            64,
            image::Rgb([255; 3]),
        ));
        let spots = LyricsBackdrop::from_image(&white, 1).spots;
        let motion = Motion::at(40., 1.6);
        let mut gpu = GpuSwirl::with_driver(D3D_DRIVER_TYPE_WARP).unwrap();
        let mut draw = |style, level| {
            let scene = Scene::only(style, [level; BANDS]);
            let image = gpu
                .draw((FIELD_W, FIELD_H), &spots, &motion, &scene, SHEEN)
                .unwrap();
            let greens: Vec<u32> = image.pixels().map(|p| u32::from(p[1])).collect();
            let most = greens.iter().copied().max().unwrap();
            (greens.iter().sum::<u32>() / greens.len() as u32, most)
        };
        for style in BackgroundStyle::ALL.into_iter().skip(1) {
            let (quiet, loud) = (draw(style, 0.), draw(style, 1.));
            assert!(loud.0 > quiet.0 + 8, "{style:?}: {quiet:?} then {loud:?}");
            assert!(loud.1 < 160, "{style:?} gets as bright as {}", loud.1);
        }
    }

    #[test]
    fn no_style_jumps_when_a_clock_goes_around() {
        let spots = LyricsBackdrop::from_accent(0xf06292).spots;
        let mut gpu = GpuSwirl::with_driver(D3D_DRIVER_TYPE_WARP).unwrap();
        // Right before and after each of them does. So close together, nothing
        // gets far by just moving.
        const STEP: f64 = 0.001;
        let clocks: Vec<_> = (0..25_000)
            .map(|i| Motion::at(f64::from(i) * STEP, 1.6).clocks)
            .collect();
        let wraps: Vec<f64> = (0..clocks.len() - 1)
            .filter(|&i| (0..BANDS).any(|c| clocks[i + 1][c] < clocks[i][c]))
            .map(|i| i as f64 * STEP)
            .collect();
        assert!(wraps.len() >= BANDS);
        for style in BackgroundStyle::ALL {
            let scene = Scene::only(style, [0.6; BANDS]);
            for &t in &wraps {
                let mut at = |t| {
                    let motion = Motion::at(t, 1.6);
                    gpu.draw((64, 40), &spots, &motion, &scene, SHEEN).unwrap()
                };
                let (was, is) = (at(t), at(t + STEP));
                let pairs = was.as_raw().iter().zip(is.as_raw());
                let most = pairs.map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(most <= 4, "{style:?} jumps by {most} at {t}");
            }
        }
    }

    #[test]
    fn a_style_starts_from_one_dark_color() {
        let spots = LyricsBackdrop::from_accent(0xf06292).spots;
        let mut gpu = GpuSwirl::with_driver(D3D_DRIVER_TYPE_WARP).unwrap();
        let scene = Scene {
            from: None,
            mix: 0.,
            ..Scene::only(BackgroundStyle::Aurora, [1.; BANDS])
        };
        let image = gpu
            .draw((64, 40), &spots, &Motion::at(3., 1.6), &scene, SHEEN)
            .unwrap();
        let first = plain_image(night(&spots));
        for pixel in image.pixels() {
            for (a, b) in pixel.0.iter().zip(first.get_pixel(0, 0).0) {
                assert!(a.abs_diff(b) <= 1, "{pixel:?}");
            }
        }
    }
}
