//! The shaders that draw the moving background of the Lyrics view, and what
//! they're told.
//!
//! GPUI runs them itself, in two steps: `image` draws the background, often
//! smaller than the view, and `window` enlarges that and adds what has to be
//! sharp. They are compiled along with the app, by build.rs.

use gpui::{ShaderSurface, ShaderSurfaceProgram};

use super::backdrop::{
    LIGHTS, Lab, Motion, ORBS, RIPPLES, SHEEN, SOFTNESS, SPOTS, Scene, night, orbs,
};
use crate::audio::spectrum::BANDS;

/// swirl.hlsl and visuals.hlsl, compiled (Windows D3D11).
#[cfg(windows)]
const PROGRAM: ShaderSurfaceProgram = ShaderSurfaceProgram {
    vertex: include_bytes!(concat!(env!("OUT_DIR"), "/vertex.cso")),
    image: include_bytes!(concat!(env!("OUT_DIR"), "/pixel.cso")),
    window: include_bytes!(concat!(env!("OUT_DIR"), "/window.cso")),
};

/// WGSL port of swirl.hlsl + visuals.hlsl (Android/Linux wgpu renderer).
/// `gpui_renderer_wgpu` compiles the single UTF-8 WGSL module from `vertex`
/// with entry points `vertex`, `pixel`, and `window`.
#[cfg(not(windows))]
const PROGRAM: ShaderSurfaceProgram = ShaderSurfaceProgram {
    vertex: include_bytes!("backdrop.wgsl"),
    image: &[],
    window: &[],
};

pub(super) fn surface() -> ShaderSurface {
    ShaderSurface::new(PROGRAM)
}

/// What the shaders are told for each frame. Matches `Params` in swirl.hlsl.
#[repr(C)]
pub(super) struct Params {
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
    seconds: f32,
    scale: f32,
    unused: [f32; 2],
    orbs: [[f32; 4]; ORBS],
    orb_colors: [[f32; 4]; ORBS],
}

impl Params {
    /// For an image of `pixels`.
    pub(super) fn new(
        (width, height): (u32, u32),
        spots: &[Lab; SPOTS],
        motion: &Motion,
        scene: &Scene,
    ) -> Self {
        let dark = night(spots);
        let (orbs, orb_colors) = orbs(spots, scene);
        Self {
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
            sheen: SHEEN,
            style_mix: scene.mix,
            pixels: [width as f32, height as f32],
            style_from: scene.from.map_or(-1, |style| style as i32),
            style: scene.style as i32,
            seconds: scene.seconds,
            scale: scene.scale,
            unused: [0.; 2],
            orbs,
            orb_colors,
        }
    }

    pub(super) fn as_bytes(&self) -> &[u8] {
        // Shaders take whole rows of four numbers, so there are no gaps.
        const { assert!(size_of::<Params>().is_multiple_of(16) && align_of::<Params>() == 4) };
        // SAFETY: it's all numbers of 4 bytes, one right after the other.
        unsafe { std::slice::from_raw_parts((&raw const *self).cast(), size_of::<Self>()) }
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

#[cfg(all(test, windows))]
pub(super) mod tests {
    use image::RgbaImage;
    use windows::Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST},
            Direct3D11::*,
            Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC},
        },
    };

    use super::{super::backdrop::*, *};
    use crate::settings::BackgroundStyle;

    const LIQUID: Scene = Scene::only(BackgroundStyle::Liquid, [0.; BANDS]);
    const SMALL: (u32, u32) = (128, 80);

    /// Draws what GPUI would, with Windows' own software driver, so this runs on
    /// any computer.
    pub(in crate::lyrics) struct Easel {
        pub(in crate::lyrics) device: ID3D11Device,
        pub(in crate::lyrics) context: ID3D11DeviceContext,
        image: Option<ID3D11PixelShader>,
        window: Option<ID3D11PixelShader>,
    }

    impl Easel {
        pub(in crate::lyrics) fn new() -> Self {
            let (mut device, mut context) = (None, None);
            // SAFETY: plain Direct3D calls here and below. The pointers are to
            // locals that outlive each call.
            unsafe {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_FLAG(0),
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
                .unwrap();
            }
            let (device, context): (ID3D11Device, ID3D11DeviceContext) =
                (device.unwrap(), context.unwrap());
            let (mut vertex, mut image, mut window) = (None, None, None);
            let mut sampler = None;
            let smooth = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: D3D11_FLOAT32_MAX,
                ComparisonFunc: D3D11_COMPARISON_ALWAYS,
                ..Default::default()
            };
            unsafe {
                device
                    .CreateVertexShader(PROGRAM.vertex, None, Some(&mut vertex))
                    .unwrap();
                device
                    .CreatePixelShader(PROGRAM.image, None, Some(&mut image))
                    .unwrap();
                device
                    .CreatePixelShader(PROGRAM.window, None, Some(&mut window))
                    .unwrap();
                device
                    .CreateSamplerState(&smooth, Some(&mut sampler))
                    .unwrap();
                context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                context.VSSetShader(vertex.as_ref(), None);
                context.PSSetSamplers(0, Some(&[sampler]));
            }
            Self {
                device,
                context,
                image,
                window,
            }
        }

        pub(in crate::lyrics) fn constants(&self, bytes: &[u8]) -> Option<ID3D11Buffer> {
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: bytes.len() as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            let mut buffer = None;
            unsafe {
                self.device
                    .CreateBuffer(&desc, None, Some(&mut buffer))
                    .unwrap();
                let source = bytes.as_ptr().cast();
                self.context
                    .UpdateSubresource(buffer.as_ref().unwrap(), 0, None, source, 0, 0);
            }
            buffer
        }

        /// Runs one of the pixel shaders, over `from` if there is one.
        fn run(
            &self,
            shader: &Option<ID3D11PixelShader>,
            params: &Params,
            (width, height): (u32, u32),
            from: Option<&ID3D11Texture2D>,
        ) -> ID3D11Texture2D {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                ..Default::default()
            };
            let placement: Vec<u8> = [0., 0., width as f32, height as f32, 1., 0., 0., 0.]
                .iter()
                .flat_map(|v: &f32| v.to_ne_bytes())
                .collect();
            let (device, context) = (&self.device, &self.context);
            let (mut texture, mut target, mut read) = (None, None, None);
            unsafe {
                device
                    .CreateTexture2D(&desc, None, Some(&mut texture))
                    .unwrap();
                let texture: ID3D11Texture2D = texture.unwrap();
                device
                    .CreateRenderTargetView(&texture, None, Some(&mut target))
                    .unwrap();
                if let Some(from) = from {
                    device
                        .CreateShaderResourceView(from, None, Some(&mut read))
                        .unwrap();
                }
                context.PSSetShader(shader.as_ref(), None);
                let buffers = [params.as_bytes(), &placement].map(|bytes| self.constants(bytes));
                context.PSSetConstantBuffers(0, Some(&buffers));
                context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                    Width: width as f32,
                    Height: height as f32,
                    MaxDepth: 1.,
                    ..Default::default()
                }]));
                context.OMSetRenderTargets(Some(&[target]), None);
                context.PSSetShaderResources(0, Some(&[read]));
                context.Draw(3, 0);
                context.PSSetShaderResources(0, Some(&[None]));
                context.OMSetRenderTargets(None, None);
                texture
            }
        }

        pub(in crate::lyrics) fn read(&self, image: &ID3D11Texture2D) -> RgbaImage {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            let mut readable = None;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: while mapped, the image has `Height` rows, `RowPitch`
            // apart, of at least 4 bytes for each pixel.
            unsafe {
                image.GetDesc(&mut desc);
                let copy = D3D11_TEXTURE2D_DESC {
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    ..desc
                };
                self.device
                    .CreateTexture2D(&copy, None, Some(&mut readable))
                    .unwrap();
                let readable: ID3D11Texture2D = readable.unwrap();
                self.context.CopyResource(&readable, image);
                self.context
                    .Map(&readable, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .unwrap();
                let mut pixels = Vec::new();
                for y in 0..desc.Height as usize {
                    let row = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                    pixels.extend_from_slice(std::slice::from_raw_parts(
                        row,
                        desc.Width as usize * 4,
                    ));
                }
                self.context.Unmap(&readable, 0);
                RgbaImage::from_raw(desc.Width, desc.Height, pixels).unwrap()
            }
        }

        /// The image alone, with red first.
        fn draw(
            &self,
            size: (u32, u32),
            spots: &[Lab; SPOTS],
            motion: &Motion,
            scene: &Scene,
        ) -> RgbaImage {
            let params = Params::new(size, spots, motion, scene);
            self.read(&self.run(&self.image, &params, size, None))
        }

        /// The image as it looks on a window of size `shown`.
        fn draw_on_window(
            &self,
            size: (u32, u32),
            shown: (u32, u32),
            spots: &[Lab; SPOTS],
            motion: &Motion,
            scene: &Scene,
        ) -> RgbaImage {
            let params = Params::new(size, spots, motion, scene);
            let image = self.run(&self.image, &params, size, None);
            self.read(&self.run(&self.window, &params, shown, Some(&image)))
        }
    }

    fn lab([r, g, b]: [u8; 3]) -> Lab {
        Lab::from_rgb([r, g, b].map(|c| f32::from(c) / 255.))
    }

    fn plain_cover(color: [u8; 3]) -> LyricsBackdrop {
        let cover = image::RgbImage::from_pixel(64, 64, image::Rgb(color));
        LyricsBackdrop::from_image(&image::DynamicImage::ImageRgb8(cover), 1)
    }

    #[test]
    fn colors_stay_dark_enough_for_white_lyrics() {
        let easel = Easel::new();
        for color in [[255, 255, 255], [255, 240, 0], [0, 255, 255], [255, 0, 255]] {
            let spots = plain_cover(color).spots;
            let image = easel.draw(SMALL, &spots, &Motion::at(3., 1.6), &LIQUID);
            for pixel in image.pixels() {
                let [r, g, b, _] = pixel.0;
                assert!(lab([r, g, b]).l < 0.70, "{color:?} gave {:?}", pixel.0);
            }
        }
    }

    #[test]
    fn the_liquid_shows_all_colors_and_moves() {
        let colors = [[160, 20, 30], [20, 60, 150], [20, 120, 40]];
        let spots = std::array::from_fn(|i| lab(colors[i % 3]));
        let easel = Easel::new();
        let first = easel.draw(SMALL, &spots, &Motion::at(10., 1.6), &LIQUID);
        for want in colors {
            let near = first
                .pixels()
                .filter(|p| lab([p[0], p[1], p[2]]).distance(lab(want)) < 0.09)
                .count();
            assert!(near > 60, "only {near} pixels of {want:?}");
        }
        assert_ne!(
            first,
            easel.draw(SMALL, &spots, &Motion::at(11., 1.6), &LIQUID)
        );
    }

    #[test]
    fn the_window_gets_the_same_picture_enlarged() {
        let spots = LyricsBackdrop::from_accent(0xf06292).spots;
        let motion = Motion::at(3., 1.6);
        let easel = Easel::new();
        for (shown, most) in [(SMALL, 1), ((SMALL.0 * 3, SMALL.1 * 3), 3)] {
            let small = easel.draw(SMALL, &spots, &motion, &LIQUID);
            let big = easel.draw_on_window(SMALL, shown, &spots, &motion, &LIQUID);
            let times = shown.0 / SMALL.0;
            for (x, y, pixel) in small.enumerate_pixels() {
                // The middle one of those that this one turned into.
                let there = big.get_pixel(x * times + times / 2, y * times + times / 2);
                for (a, b) in pixel.0.iter().zip(there.0) {
                    assert!(a.abs_diff(b) <= most, "{pixel:?} became {there:?}");
                }
            }
        }
    }

    #[test]
    fn stars_are_sharp_and_hide_behind_dust() {
        let spots = LyricsBackdrop::from_accent(0x3366cc).spots;
        let motion = Motion::at(40., 1.6);
        let easel = Easel::new();
        let shown = (1280, 800);
        let stars = |level: f32| {
            let scene = Scene::only(BackgroundStyle::Nebula, [level; BANDS]);
            let image = easel.draw_on_window((320, 200), shown, &spots, &motion, &scene);
            let light = |x: u32, y: u32| i32::from(image.get_pixel(x, y).0[1]);
            // Much brighter than what's three pixels away on both sides.
            let mut dust = Vec::new();
            for y in 0..shown.1 {
                for x in 3..shown.0 - 3 {
                    let around = light(x - 3, y).max(light(x + 3, y));
                    if light(x, y) > around + 40 {
                        dust.push(around);
                    }
                }
            }
            dust
        };
        let (quiet, loud) = (stars(0.), stars(1.));
        assert!(quiet.len() > 150, "{} star pixels", quiet.len());
        assert!(!loud.is_empty());
        assert!(loud.iter().all(|dust| *dust < 100), "{loud:?}");
    }
    #[test]
    fn sheen_keeps_colors_dark_enough_for_white_lyrics() {
        let spots = plain_cover([255; 3]).spots;
        let easel = Easel::new();
        let image = easel.draw(SMALL, &spots, &Motion::at(3., 1.6), &LIQUID);
        let brightest = image.pixels().map(|p| p[1]).max().unwrap();
        assert!((90..160).contains(&brightest), "{brightest}");
    }

    #[test]
    fn draws_at_any_size() {
        let spots = LyricsBackdrop::from_accent(0xf06292).spots;
        let easel = Easel::new();
        for size in [(64, 40), (333, 217), (64, 40)] {
            let image = easel.draw(size, &spots, &Motion::at(3., 1.6), &LIQUID);
            assert_eq!(image.dimensions(), size);
            let corner = image.get_pixel(size.0 - 1, size.1 - 1);
            assert!(corner.0[..3].iter().any(|c| *c > 10), "{corner:?}");
        }
    }

    #[test]
    fn sheen_is_continuous_when_phases_wrap_mod_tau() {
        let spots = LyricsBackdrop::from_accent(0x4fc3f7).spots;
        let easel = Easel::new();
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
        let a = easel.draw((64, 40), &spots, &before, &LIQUID);
        let b = easel.draw((64, 40), &spots, &after, &LIQUID);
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
        let spots = plain_cover([255; 3]).spots;
        let motion = Motion::at(40., 1.6);
        let easel = Easel::new();
        let draw = |style, level| {
            let scene = Scene::only(style, [level; BANDS]);
            let image = easel.draw(SMALL, &spots, &motion, &scene);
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
        let easel = Easel::new();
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
                let at = |t| {
                    let motion = Motion::at(t, 1.6);
                    easel.draw((64, 40), &spots, &motion, &scene)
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
        let easel = Easel::new();
        let scene = Scene {
            from: None,
            mix: 0.,
            ..Scene::only(BackgroundStyle::Aurora, [1.; BANDS])
        };
        let image = easel.draw((64, 40), &spots, &Motion::at(3., 1.6), &scene);
        let dark = night(&spots).to_rgb().map(|c| (c * 255.).round() as u8);
        for pixel in image.pixels() {
            for (a, b) in pixel.0.iter().zip(dark) {
                assert!(a.abs_diff(b) <= 1, "{pixel:?}");
            }
        }
    }
}
