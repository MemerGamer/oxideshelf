use crate::engine::{AppId, Screenshot};
use egui::{ColorImage, Pos2, Rect, TextureHandle, TextureOptions};
use std::{
    collections::HashMap,
    io::Cursor,
    sync::{mpsc, Arc, Mutex},
    thread,
};

pub const MAX_ICON_BYTES: usize = 64 * 1024;
pub const MAX_SCREENSHOT_BYTES: usize = 1024 * 1024;
pub const MAX_IMAGE_DIM: u32 = 2000;
pub const SCREENSHOT_PREVIEW_MAX_DIM: usize = 680;
const ICON_CELL: usize = 96;

/// Decodes a PNG buffer into an RGBA `ColorImage`, enforcing size and dimension limits.
pub fn decode_png(bytes: &[u8], max_bytes: usize) -> Option<ColorImage> {
    if bytes.is_empty() || bytes.len() > max_bytes {
        return None;
    }
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    if info.width == 0
        || info.height == 0
        || info.width > MAX_IMAGE_DIM
        || info.height > MAX_IMAGE_DIM
    {
        return None;
    }
    let buf_size = reader.output_buffer_size()?;
    if buf_size > (MAX_IMAGE_DIM as usize) * (MAX_IMAGE_DIM as usize) * 4 {
        return None;
    }
    let mut raw = vec![0u8; buf_size];
    let frame = reader.next_frame(&mut raw).ok()?;
    let w = frame.width as usize;
    let h = frame.height as usize;
    let data = &raw[..frame.buffer_size()];

    let rgba = match frame.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(w * h * 4);
            for &[r, g, b] in data.as_chunks::<3>().0 {
                out.extend_from_slice(&[r, g, b, 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(w * h * 4);
            for &[g, a] in data.as_chunks::<2>().0 {
                out.extend_from_slice(&[g, g, g, a]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(w * h * 4);
            for &g in data {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::Indexed => return None,
    };

    if rgba.len() != w * h * 4 {
        return None;
    }
    Some(ColorImage::from_rgba_unmultiplied([w, h], &rgba))
}

/// All catalog app icons packed into a single GPU texture atlas so the first frame
/// uploads once and renders all cards with minimal draw overhead.
#[derive(Default)]
pub struct IconAtlas {
    texture: Option<TextureHandle>,
    uvs: HashMap<String, Rect>,
    decoded: HashMap<String, ColorImage>,
    dirty: bool,
}

impl IconAtlas {
    /// Decodes an initial batch of icons synchronously so they are ready for the first frame.
    pub fn seed_from_pngs(&mut self, icons: impl Iterator<Item = (String, Arc<[u8]>)>) {
        for (id, bytes) in icons {
            if let Some(img) = decode_png(&bytes, MAX_ICON_BYTES) {
                self.decoded.insert(id, img);
                self.dirty = true;
            }
        }
    }

    pub fn insert_decoded(&mut self, items: Vec<(AppId, ColorImage)>) {
        if items.is_empty() {
            return;
        }
        for (id, img) in items {
            self.decoded.insert(id.0, img);
        }
        self.dirty = true;
    }

    /// Uploads or updates the single atlas texture once whenever icons changed.
    pub fn ensure_uploaded(&mut self, ctx: &egui::Context) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        self.uvs.clear();

        if self.decoded.is_empty() {
            self.texture = None;
            return;
        }

        let mut keys: Vec<&String> = self.decoded.keys().collect();
        keys.sort();

        let count = keys.len();
        let cols = (count as f32).sqrt().ceil() as usize;
        let rows = count.div_ceil(cols);
        let atlas_w = cols * ICON_CELL;
        let atlas_h = rows * ICON_CELL;
        let mut rgba = vec![0u8; atlas_w * atlas_h * 4];

        for (slot, key) in keys.iter().enumerate() {
            let col = slot % cols;
            let row = slot / cols;
            let ox = col * ICON_CELL;
            let oy = row * ICON_CELL;

            let img = &self.decoded[*key];
            blit_scaled_rgba(img, &mut rgba, atlas_w, ox, oy, ICON_CELL, ICON_CELL);

            // Half-texel inset prevents bleeding from neighboring cells during linear filtering
            let u0 = (ox as f32 + 0.5) / atlas_w as f32;
            let v0 = (oy as f32 + 0.5) / atlas_h as f32;
            let u1 = ((ox + ICON_CELL) as f32 - 0.5) / atlas_w as f32;
            let v1 = ((oy + ICON_CELL) as f32 - 0.5) / atlas_h as f32;
            self.uvs.insert(
                (*key).clone(),
                Rect::from_min_max(Pos2::new(u0, v0), Pos2::new(u1, v1)),
            );
        }

        let atlas_image = ColorImage::from_rgba_unmultiplied([atlas_w, atlas_h], &rgba);
        self.texture =
            Some(ctx.load_texture("oxideshelf_icon_atlas", atlas_image, TextureOptions::LINEAR));
    }

    pub fn lookup(&self, app_id: &str) -> Option<(egui::TextureId, Rect)> {
        let tex = self.texture.as_ref()?;
        let uv = *self.uvs.get(app_id)?;
        Some((tex.id(), uv))
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.decoded.len()
    }
}

fn blit_scaled_rgba(
    src: &ColorImage,
    dst: &mut [u8],
    dst_stride_px: usize,
    ox: usize,
    oy: usize,
    tw: usize,
    th: usize,
) {
    let [sw, sh] = src.resolution();
    let pixels = src.pixels();
    if sw == 0 || sh == 0 {
        return;
    }
    if sw == tw && sh == th {
        for y in 0..th {
            let dst_row = ((oy + y) * dst_stride_px + ox) * 4;
            let src_row = y * sw;
            for x in 0..tw {
                let px = pixels[src_row + x];
                let i = dst_row + x * 4;
                dst[i] = px.r();
                dst[i + 1] = px.g();
                dst[i + 2] = px.b();
                dst[i + 3] = px.a();
            }
        }
        return;
    }
    // Simple bilinear scale when an icon is not already 96x96
    for y in 0..th {
        let sy = ((y as f32 + 0.5) * sh as f32 / th as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let fy = sy - y0 as f32;
        let dst_row = ((oy + y) * dst_stride_px + ox) * 4;
        for x in 0..tw {
            let sx = ((x as f32 + 0.5) * sw as f32 / tw as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let fx = sx - x0 as f32;

            let p00 = pixels[y0 * sw + x0];
            let p10 = pixels[y0 * sw + x1];
            let p01 = pixels[y1 * sw + x0];
            let p11 = pixels[y1 * sw + x1];

            let mix = |a: u8, b: u8, c: u8, d: u8| -> u8 {
                let top = a as f32 + (b as f32 - a as f32) * fx;
                let bot = c as f32 + (d as f32 - c as f32) * fx;
                (top + (bot - top) * fy).round().clamp(0.0, 255.0) as u8
            };

            let i = dst_row + x * 4;
            dst[i] = mix(p00.r(), p10.r(), p01.r(), p11.r());
            dst[i + 1] = mix(p00.g(), p10.g(), p01.g(), p11.g());
            dst[i + 2] = mix(p00.b(), p10.b(), p01.b(), p11.b());
            dst[i + 3] = mix(p00.a(), p10.a(), p01.a(), p11.a());
        }
    }
}

pub fn downscale_color_image(src: &ColorImage, max_dim: usize) -> ColorImage {
    let [sw, sh] = src.resolution();
    if sw == 0 || sh == 0 || (sw <= max_dim && sh <= max_dim) {
        return src.clone();
    }
    let scale = (max_dim as f32 / sw as f32).min(max_dim as f32 / sh as f32);
    let tw = ((sw as f32 * scale).round() as usize).max(1);
    let th = ((sh as f32 * scale).round() as usize).max(1);
    let mut rgba = vec![0u8; tw * th * 4];
    blit_scaled_rgba(src, &mut rgba, tw, 0, 0, tw, th);
    ColorImage::from_rgba_unmultiplied([tw, th], &rgba)
}

pub struct DecodedScreenshot {
    pub preview: ColorImage,
    pub full_size: [usize; 2],
    pub png: Arc<[u8]>,
    pub alt: String,
}

pub struct UploadedScreenshot {
    pub texture: TextureHandle,
    pub preview_size: egui::Vec2,
    pub full_size: egui::Vec2,
    pub png: Arc<[u8]>,
    pub alt: String,
}

impl UploadedScreenshot {
    pub fn needs_full_decode(&self) -> bool {
        self.full_size != self.preview_size
    }
}

pub struct LightboxTexture {
    pub index: usize,
    pub texture: TextureHandle,
    pub size: egui::Vec2,
}

pub enum ScreenshotGallery {
    Idle,
    Loading {
        app: AppId,
    },
    Loaded {
        app: AppId,
        images: Vec<UploadedScreenshot>,
        active: usize,
        full_view: Option<LightboxTexture>,
        loading_full_index: Option<usize>,
    },
}

impl ScreenshotGallery {
    pub fn clear(&mut self) {
        *self = Self::Idle;
    }

    pub fn start_loading(&mut self, app: AppId) {
        *self = Self::Loading { app };
    }

    pub fn set_decoded(
        &mut self,
        ctx: &egui::Context,
        app: AppId,
        decoded: Vec<DecodedScreenshot>,
    ) {
        let mut uploaded = Vec::with_capacity(decoded.len());
        for (idx, item) in decoded.into_iter().enumerate() {
            let [pw, ph] = item.preview.resolution();
            let preview_size = egui::vec2(pw as f32, ph as f32);
            let full_size = egui::vec2(item.full_size[0] as f32, item.full_size[1] as f32);
            let texture = ctx.load_texture(
                format!("oxideshelf_shot_{}_{idx}", app.0),
                item.preview,
                TextureOptions::LINEAR,
            );
            uploaded.push(UploadedScreenshot {
                texture,
                preview_size,
                full_size,
                png: item.png,
                alt: item.alt,
            });
        }
        *self = Self::Loaded {
            app,
            images: uploaded,
            active: 0,
            full_view: None,
            loading_full_index: None,
        };
    }

    pub fn close_lightbox(&mut self) {
        if let Self::Loaded {
            full_view,
            loading_full_index,
            ..
        } = self
        {
            *full_view = None;
            *loading_full_index = None;
        }
    }

    pub fn step_active(&mut self, delta: isize) {
        if let Self::Loaded {
            images,
            active,
            full_view,
            loading_full_index,
            ..
        } = self
        {
            if images.is_empty() {
                return;
            }
            let max_idx = images.len().saturating_sub(1) as isize;
            let next = (*active as isize + delta).clamp(0, max_idx) as usize;
            if next != *active {
                *active = next;
                *full_view = None;
                *loading_full_index = None;
            }
        }
    }

    pub fn pending_full_request(&mut self) -> Option<(AppId, usize, Arc<[u8]>)> {
        let Self::Loaded {
            app,
            images,
            active,
            full_view,
            loading_full_index,
        } = self
        else {
            return None;
        };
        let shot = images.get(*active)?;
        if !shot.needs_full_decode() {
            return None;
        }
        if full_view.as_ref().is_some_and(|fv| fv.index == *active) {
            return None;
        }
        if *loading_full_index == Some(*active) {
            return None;
        }
        *full_view = None;
        *loading_full_index = Some(*active);
        Some((app.clone(), *active, Arc::clone(&shot.png)))
    }

    pub fn set_full_decoded(
        &mut self,
        ctx: &egui::Context,
        app_id: &AppId,
        index: usize,
        img: Option<ColorImage>,
    ) {
        let Self::Loaded {
            app,
            active,
            full_view,
            loading_full_index,
            ..
        } = self
        else {
            return;
        };
        if app != app_id || *active != index {
            return;
        }
        *loading_full_index = None;
        let Some(img) = img else {
            return;
        };
        let [w, h] = img.resolution();
        let texture = ctx.load_texture(
            format!("oxideshelf_shot_full_{}_{index}", app.0),
            img,
            TextureOptions::LINEAR,
        );
        *full_view = Some(LightboxTexture {
            index,
            texture,
            size: egui::vec2(w as f32, h as f32),
        });
    }

    #[cfg(test)]
    pub fn is_loading_full(&self) -> bool {
        matches!(
            self,
            Self::Loaded {
                loading_full_index: Some(_),
                ..
            }
        )
    }

    #[cfg(test)]
    pub fn has_full_texture(&self) -> bool {
        matches!(
            self,
            Self::Loaded {
                full_view: Some(_),
                ..
            }
        )
    }

    pub fn is_for(&self, app_id: &AppId) -> bool {
        match self {
            Self::Idle => false,
            Self::Loading { app } | Self::Loaded { app, .. } => app == app_id,
        }
    }
}

enum MediaJob {
    Icons(Vec<(AppId, Arc<[u8]>)>),
    Screenshots {
        app: AppId,
        images: Vec<Screenshot>,
    },
    FullScreenshot {
        app: AppId,
        index: usize,
        png: Arc<[u8]>,
    },
}

pub enum DecodedMedia {
    Icons(Vec<(AppId, ColorImage)>),
    Screenshots {
        app: AppId,
        images: Vec<DecodedScreenshot>,
    },
    FullScreenshot {
        app: AppId,
        index: usize,
        image: Option<ColorImage>,
    },
}

/// Decodes incoming icons and screenshots on a dedicated background thread so the UI
/// thread never stalls on PNG decompression.
pub struct MediaDecoder {
    tx: mpsc::Sender<MediaJob>,
    ready: Arc<Mutex<Vec<DecodedMedia>>>,
}

impl MediaDecoder {
    pub fn start(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (tx, rx) = mpsc::channel::<MediaJob>();
        let ready = Arc::new(Mutex::new(Vec::new()));
        let ready_bg = Arc::clone(&ready);

        let _ = thread::Builder::new()
            .name("oxideshelf-media".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    match job {
                        MediaJob::Icons(raw_icons) => {
                            let decoded: Vec<(AppId, ColorImage)> = raw_icons
                                .into_iter()
                                .filter_map(|(id, bytes)| {
                                    decode_png(&bytes, MAX_ICON_BYTES).map(|img| (id, img))
                                })
                                .collect();
                            if !decoded.is_empty() {
                                ready_bg
                                    .lock()
                                    .expect("media queue lock")
                                    .push(DecodedMedia::Icons(decoded));
                                wake();
                            }
                        }
                        MediaJob::Screenshots { app, images } => {
                            let decoded: Vec<DecodedScreenshot> = images
                                .into_iter()
                                .filter_map(|s| {
                                    let full = decode_png(&s.png, MAX_SCREENSHOT_BYTES)?;
                                    let full_size = full.resolution();
                                    let preview =
                                        downscale_color_image(&full, SCREENSHOT_PREVIEW_MAX_DIM);
                                    Some(DecodedScreenshot {
                                        preview,
                                        full_size,
                                        png: s.png,
                                        alt: s.alt,
                                    })
                                })
                                .collect();
                            ready_bg.lock().expect("media queue lock").push(
                                DecodedMedia::Screenshots {
                                    app,
                                    images: decoded,
                                },
                            );
                            wake();
                        }
                        MediaJob::FullScreenshot { app, index, png } => {
                            let image = decode_png(&png, MAX_SCREENSHOT_BYTES);
                            ready_bg
                                .lock()
                                .expect("media queue lock")
                                .push(DecodedMedia::FullScreenshot { app, index, image });
                            wake();
                        }
                    }
                }
            });

        Self { tx, ready }
    }

    pub fn decode_icons(&self, icons: Vec<(AppId, Arc<[u8]>)>) {
        let _ = self.tx.send(MediaJob::Icons(icons));
    }

    pub fn decode_screenshots(&self, app: AppId, images: Vec<Screenshot>) {
        let _ = self.tx.send(MediaJob::Screenshots { app, images });
    }

    pub fn decode_full_screenshot(&self, app: AppId, index: usize, png: Arc<[u8]>) {
        let _ = self.tx.send(MediaJob::FullScreenshot { app, index, png });
    }

    pub fn poll(&self) -> Vec<DecodedMedia> {
        let mut guard = self.ready.lock().expect("media queue lock");
        std::mem::take(&mut *guard)
    }
}
