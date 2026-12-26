//! What draws the lyric being sung, on the graphics card. Its letters stay there
//! for as long as the line does: every frame of the wipe is a few new numbers for
//! the shaders in wipe.hlsl, and nothing is laid out or painted again.

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
use gpui::{Hsla, Rgba, ShaderText, ShaderTextProgram};

use super::sweep::Sweep;
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
use super::sweep::{Path, RISE, SINK};

/// wipe.hlsl, compiled along with the app by build.rs (Windows D3D11).
#[cfg(windows)]
const PROGRAM: ShaderTextProgram = ShaderTextProgram {
    vertex: include_bytes!(concat!(env!("OUT_DIR"), "/wipe_vertex.cso")),
    pixel: include_bytes!(concat!(env!("OUT_DIR"), "/wipe_pixel.cso")),
};

/// The same for wgpu.
#[cfg(not(any(windows, target_os = "macos", target_os = "ios")))]
const PROGRAM: ShaderTextProgram = ShaderTextProgram {
    vertex: include_bytes!("wipe.wgsl"),
    pixel: &[],
};

/// What the shaders are told for each frame. Matches `Params` in wipe.hlsl
/// and wipe.wgsl.
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Params {
    color: [f32; 4],
    unlit: f32,
    lit: f32,
    lift: f32,
    seconds: f32,
    soft: [f32; 2],
    scale: f32,
    rise: f32,
    sink: f32,
    unused: [f32; 3],
}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
impl Params {
    fn as_bytes(&self) -> &[u8] {
        // Shaders take whole rows of four numbers, so there are no gaps.
        const { assert!(size_of::<Params>().is_multiple_of(16) && align_of::<Params>() == 4) };
        // SAFETY: it's all numbers of 4 bytes, one right after the other.
        unsafe { std::slice::from_raw_parts((&raw const *self).cast(), size_of::<Self>()) }
    }
}

/// A line that has been painted, and can be moved through its wipe.
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub struct Swept {
    text: ShaderText,
    path: Path,
    params: Params,
}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
impl Swept {
    /// `lift` is how high letters go, in pixels on screen, of which there are
    /// `scale` for each that the text is laid out in.
    pub(super) fn new(
        path: Path,
        sweep: &Sweep,
        (unlit, lit): (Hsla, Hsla),
        lift: f32,
        scale: f32,
    ) -> Self {
        let Rgba { r, g, b, .. } = lit.into();
        let params = Params {
            color: [r, g, b, 1.],
            unlit: unlit.a,
            lit: lit.a,
            lift,
            seconds: 0.,
            soft: [0.; 2],
            scale,
            rise: RISE,
            sink: SINK,
            unused: [0.; 3],
        };
        let swept = Self {
            text: ShaderText::new(PROGRAM, params.as_bytes()),
            path,
            params,
        };
        swept.move_to(sweep);
        swept
    }

    /// Show it as far through its wipe as `sweep` is, from the next time that the
    /// window is presented.
    pub fn move_to(&self, sweep: &Sweep) {
        let (from, to) = self.path.soft_edge(sweep.elapsed);
        let params = Params {
            seconds: sweep.elapsed,
            soft: [from, to],
            ..self.params
        };
        self.text.set_params(params.as_bytes());
    }

    pub(super) fn text(&self) -> ShaderText {
        self.text.clone()
    }

    /// What a letter from `start` to `end` along the text has to say to the
    /// shaders. Its row is `row_shift` from there, across the window, and `seen`
    /// is how opaque that is.
    pub(super) fn letter(&self, start: f32, end: f32, row_shift: f32, seen: f32) -> [f32; 8] {
        let (passed, tempo) = self.path.passes(start);
        [start, end, row_shift, seen, passed, tempo, 0., 0.]
    }
}

/// There, the line is painted again for every frame: see `paint_swept`.
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub struct Swept;

#[cfg(any(target_os = "macos", target_os = "ios"))]
impl Swept {
    pub fn move_to(&self, _: &Sweep) {}
}

#[cfg(all(test, windows))]
pub(crate) mod tests {
    use gpui::{ShaderTextGlyph, ShaderTextPlacement, black};
    use image::RgbaImage;
    use windows::Win32::Graphics::{
        Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
        Direct3D11::*,
        Dxgi::Common::{
            DXGI_FORMAT, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
        },
    };

    use super::{super::gpu::tests::Easel, *};
    use crate::lyrics::sweep::FEATHER;

    /// How big the letters are, all of them solid.
    const SIDE: usize = 20;

    fn texture(
        easel: &Easel,
        (width, height): (usize, usize),
        format: DXGI_FORMAT,
        pixel: &[u8],
        usage: D3D11_BIND_FLAG,
    ) -> ID3D11Texture2D {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width as u32,
            Height: height as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: usage.0 as u32,
            ..Default::default()
        };
        let pixels = pixel.repeat(width * height);
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: (width * pixel.len()) as u32,
            SysMemSlicePitch: 0,
        };
        let mut texture = None;
        // SAFETY: a plain Direct3D call, with as many bytes as the texture has.
        unsafe {
            easel
                .device
                .CreateTexture2D(&desc, Some(&data), Some(&mut texture))
                .unwrap();
        }
        texture.unwrap()
    }

    /// Letters side by side as they'd be on a black window, starting at 10, 10.
    fn draw(swept: &Swept, letters: usize, kind: u32) -> RgbaImage {
        let glyphs: Vec<_> = (0..letters)
            .map(|i| {
                let start = (i * SIDE) as f32;
                ShaderTextGlyph {
                    origin: [10. + start, 10.],
                    size: [SIDE as f32; 2],
                    kind,
                    data: swept.letter(start, start + SIDE as f32, -10., 1.),
                    ..Default::default()
                }
            })
            .collect();
        let size = ((letters * SIDE + 20) as u32, SIDE as u32 + 20);
        draw_text(&swept.text, size, &glyphs, SIDE as u32)
    }

    /// Text on a black window of this size. Its letters are solid and all of the
    /// same kind, and `side` pixels wide and tall. Emojis are red.
    pub(crate) fn draw_text(
        text: &ShaderText,
        size: (u32, u32),
        glyphs: &[ShaderTextGlyph],
        side: u32,
    ) -> RgbaImage {
        let easel = Easel::new();
        let (device, context) = (&easel.device, &easel.context);
        let size = (size.0 as usize, size.1 as usize);
        let side = side as usize;
        let (format, pixel) = match glyphs[0].kind {
            0 => (DXGI_FORMAT_R8_UNORM, &[255][..]),
            1 => (DXGI_FORMAT_R8G8B8A8_UNORM, &[255, 0, 0, 255][..]),
            _ => (DXGI_FORMAT_R8G8B8A8_UNORM, &[255; 4][..]),
        };
        let tile = texture(
            &easel,
            (side, side),
            format,
            pixel,
            D3D11_BIND_SHADER_RESOURCE,
        );
        let window = texture(
            &easel,
            size,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            &[0, 0, 0, 255],
            D3D11_BIND_RENDER_TARGET,
        );
        let placement = ShaderTextPlacement {
            window_size: [size.0 as f32, size.1 as f32],
            opacity: 1.,
            clip: [0., 0., size.0 as f32, size.1 as f32],
            ..Default::default()
        };
        // SAFETY: it's all numbers of 4 bytes, one right after the other.
        let placement = unsafe {
            std::slice::from_raw_parts(
                (&raw const placement).cast::<u8>(),
                size_of::<ShaderTextPlacement>(),
            )
        };
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of_val(glyphs) as u32,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
            StructureByteStride: size_of::<ShaderTextGlyph>() as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: glyphs.as_ptr().cast(),
            ..Default::default()
        };
        let blend = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_SRC1_COLOR,
            DestBlend: D3D11_BLEND_INV_SRC1_COLOR,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_ZERO,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let blend = D3D11_BLEND_DESC {
            RenderTarget: [blend; 8],
            ..Default::default()
        };
        let (mut vertex, mut pixel, mut buffer) = (None, None, None);
        let (mut letters, mut tiles, mut target, mut mix) = (None, None, None, None);
        let params = text.with_params(|params| easel.constants(params));
        let constants = [params, easel.constants(placement)];
        // SAFETY: plain Direct3D calls. The pointers are to locals that outlive
        // each call.
        unsafe {
            device
                .CreateVertexShader(text.program().vertex, None, Some(&mut vertex))
                .unwrap();
            device
                .CreatePixelShader(text.program().pixel, None, Some(&mut pixel))
                .unwrap();
            device
                .CreateBuffer(&desc, Some(&data), Some(&mut buffer))
                .unwrap();
            let buffer = buffer.unwrap();
            device
                .CreateShaderResourceView(&buffer, None, Some(&mut letters))
                .unwrap();
            device
                .CreateShaderResourceView(&tile, None, Some(&mut tiles))
                .unwrap();
            device
                .CreateRenderTargetView(&window, None, Some(&mut target))
                .unwrap();
            device.CreateBlendState(&blend, Some(&mut mix)).unwrap();
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.VSSetShader(vertex.as_ref(), None);
            context.PSSetShader(pixel.as_ref(), None);
            context.VSSetConstantBuffers(0, Some(&constants));
            context.PSSetConstantBuffers(0, Some(&constants));
            context.VSSetShaderResources(1, Some(&[letters.clone()]));
            context.PSSetShaderResources(0, Some(&[tiles, letters]));
            context.OMSetBlendState(mix.as_ref(), None, u32::MAX);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: size.0 as f32,
                Height: size.1 as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            context.OMSetRenderTargets(Some(&[target]), None);
            context.DrawInstanced(4, glyphs.len() as u32, 0, 0);
            context.OMSetRenderTargets(None, None);
        }
        easel.read(&window)
    }

    const LETTERS: usize = 10;

    /// Ten letters, wiped in two seconds.
    fn swept(elapsed: f32, lift: f32) -> (Swept, Path) {
        let sweep = Sweep::steady(elapsed, 2., LETTERS);
        let path = || sweep.path((LETTERS * SIDE) as f32, |at| (at * SIDE) as f32);
        let white = |a| Hsla {
            l: 1.,
            a,
            ..black()
        };
        let swept = Swept::new(path(), &sweep, (white(0.2), white(1.)), lift, 1.);
        (swept, path())
    }

    #[test]
    fn letters_are_lit_behind_the_edge_and_dim_ahead_of_it() {
        let (swept, path) = swept(1., 0.);
        let image = draw(&swept, LETTERS, 0);
        let (from, to) = path.soft_edge(1.);
        assert!((to - from - FEATHER).abs() < 1e-3);
        for x in 0..(LETTERS * SIDE) as u32 {
            let along = x as f32 + 0.5;
            let strength = ((to - along) / (to - from)).clamp(0., 1.);
            let want = 255. * (0.2 + 0.8 * strength);
            for y in [10, 29] {
                let got = f32::from(image.get_pixel(10 + x, y).0[0]);
                assert!((got - want).abs() <= 1.5, "{x}: {got}, not {want}");
            }
            assert_eq!(image.get_pixel(10 + x, 9).0[0], 0);
        }
    }

    #[test]
    fn letters_rise_by_parts_of_pixels() {
        const LIFT: f32 = 3.;
        let (swept, path) = swept(1., LIFT);
        let image = draw(&swept, LETTERS, 0);
        let mut between = 0;
        for letter in 0..LETTERS {
            let x = (10 + letter * SIDE) as u32;
            let up = LIFT * path.height(1., (letter * SIDE) as f32);
            // As bright as it is in the middle, times how much of it is there.
            let bright = f32::from(image.get_pixel(x, 20).0[0]);
            let rows = (0..10).map(|y| f32::from(image.get_pixel(x, y).0[0]) / bright);
            let got: f32 = rows.sum();
            assert!((got - up).abs() < 0.03, "{letter}: {got}, not {up}");
            between += usize::from(up.fract() > 0.05);
            // And missing at the bottom.
            let bottom: f32 = (20..34)
                .map(|y| f32::from(image.get_pixel(x, y).0[0]) / bright)
                .sum();
            assert!((bottom - (10. - up)).abs() < 0.03, "{letter}: {bottom}");
        }
        assert!(between > 0);
    }

    #[test]
    fn emojis_keep_their_colors() {
        let (swept, _) = swept(0., 0.);
        let image = draw(&swept, 1, 1);
        assert_eq!(image.get_pixel(20, 20).0, [255, 0, 0, 255]);
    }

    #[test]
    fn moving_it_only_changes_the_parameters() {
        let (swept, _) = swept(0.2, 0.);
        let before = draw(&swept, LETTERS, 0);
        swept.move_to(&Sweep::steady(1.5, 2., LETTERS));
        let after = draw(&swept, LETTERS, 0);
        let light = |image: &RgbaImage| image.pixels().map(|p| u32::from(p.0[0])).sum::<u32>();
        assert!(light(&after) > 2 * light(&before));
    }
}
