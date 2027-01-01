use crate::live::{check_commit_origin, LiveMedia, LiveMediaFile, LiveScreenshot};
use image::{
    codecs::{
        gif::GifDecoder,
        jpeg::JpegEncoder,
        png::{CompressionType, FilterType, PngEncoder},
    },
    imageops::{overlay, FilterType as ResizeFilter},
    AnimationDecoder, DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits,
    Rgba, RgbaImage,
};
use oxideshelf_catalog::{read_dir, App, Media, MediaScreenshot};
use resvg::{tiny_skia, usvg};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    time::Duration,
};
use ureq::ResponseExt;

const MAX_DOWNLOAD_BYTES: usize = 10 * 1024 * 1024;
const MAX_PIXELS: u64 = 40_000_000;
const MAX_DIMENSION: u32 = 20_000;
const MAX_ICON_PNG_BYTES: usize = 64 * 1024;
const MAX_SCREENSHOT_BYTES: usize = 1024 * 1024;
const MAX_SCREENSHOT_WIDTH: u32 = 1280;
const MAX_SCREENSHOT_HEIGHT: u32 = 2000;
const MAX_GIF_PIXELS: u64 = 4_000_000;
const MAX_SVG_BYTES: usize = 1024 * 1024;
const THUMB_WIDTH: u32 = 640;
const CACHE_VERSION: &str = "v1";

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaManifest {
    pub apps: BTreeMap<String, AppMediaCache>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppMediaCache {
    pub repo: String,
    pub commit: String,
    pub icon_source_path: Option<String>,
    pub screenshot_sources: Vec<MediaScreenshot>,
    pub live: LiveMedia,
    pub site_icon: Option<SiteImageRef>,
    pub site_screenshots: Vec<SiteScreenshotRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteImageRef {
    pub cache_rel: String,
    pub dist_rel: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteScreenshotRef {
    pub launcher_cache_rel: String,
    pub launcher_dist_rel: String,
    pub web_cache_rel: String,
    pub web_dist_rel: String,
    pub web_width: u32,
    pub web_height: u32,
    pub thumb_cache_rel: String,
    pub thumb_dist_rel: String,
    pub thumb_width: u32,
    pub thumb_height: u32,
    pub alt: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ShotCacheMeta {
    full_w: u32,
    full_h: u32,
    web_ext: String,
    web_w: u32,
    web_h: u32,
    sm_ext: String,
    sm_w: u32,
    sm_h: u32,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let out = hasher.finalize();
    let mut s = String::with_capacity(64);
    for b in out {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

fn cache_key(repo: &str, commit: &str, path: &str) -> String {
    let input = format!("{CACHE_VERSION}\0{repo}\0{commit}\0{path}");
    sha256_hex(input.as_bytes())[..32].to_string()
}

fn shot_cache_key(repo: &str, commit: &str, shot: &MediaScreenshot) -> String {
    match shot.frame {
        Some(frame) => cache_key(repo, commit, &format!("{}\0{frame}", shot.path)),
        None => cache_key(repo, commit, &shot.path),
    }
}

fn raw_github_url(repo: &str, commit: &str, path: &str) -> String {
    let encoded_path = path
        .split('/')
        .map(|seg| urlencoding::encode(seg).into_owned())
        .collect::<Vec<_>>()
        .join("/");
    format!("https://raw.githubusercontent.com/{repo}/{commit}/{encoded_path}")
}

fn github_blob_url(repo: &str, commit: &str, path: &str) -> String {
    let encoded_path = path
        .split('/')
        .map(|seg| urlencoding::encode(seg).into_owned())
        .collect::<Vec<_>>()
        .join("/");
    format!("https://github.com/{repo}/blob/{commit}/{encoded_path}")
}

fn allowed_response_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    if authority.contains(['@', ':']) {
        return false;
    }
    authority == "raw.githubusercontent.com"
        || authority
            .strip_suffix(".githubusercontent.com")
            .is_some_and(|prefix| !prefix.is_empty())
}

fn download_bytes(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, String> {
    let mut last_err = String::new();
    for attempt in 0..2 {
        match agent.get(url).call() {
            Ok(resp) => {
                let target = resp.get_uri().to_string();
                if !allowed_response_url(&target) {
                    return Err(format!("unexpected redirect target {target}"));
                }
                if let Some(len) = resp.body().content_length() {
                    if len > MAX_DOWNLOAD_BYTES as u64 {
                        return Err(format!(
                            "file is {len} bytes, over {MAX_DOWNLOAD_BYTES} byte limit"
                        ));
                    }
                }
                let mut reader = resp
                    .into_body()
                    .into_reader()
                    .take((MAX_DOWNLOAD_BYTES + 1) as u64);
                let mut buf = Vec::new();
                reader
                    .read_to_end(&mut buf)
                    .map_err(|e| format!("read failed: {e}"))?;
                if buf.len() > MAX_DOWNLOAD_BYTES {
                    return Err(format!("file exceeds {} byte limit", MAX_DOWNLOAD_BYTES));
                }
                return Ok(buf);
            }
            Err(e) => {
                last_err = e.to_string();
                if attempt == 0 {
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
        }
    }
    Err(last_err)
}

fn image_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(256 * 1024 * 1024);
    limits
}

fn decode_raster(bytes: &[u8]) -> Result<DynamicImage, String> {
    let mut dim_reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("format probe failed: {e}"))?;
    let format = dim_reader
        .format()
        .ok_or_else(|| "unrecognized image format".to_string())?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err(format!("unsupported raster image format {format:?}"));
    }
    dim_reader.limits(image_limits());
    let (w, h) = dim_reader
        .into_dimensions()
        .map_err(|e| format!("invalid image header: {e}"))?;
    if w == 0 || h == 0 {
        return Err("image has zero dimension".into());
    }
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(format!(
            "image {}x{} exceeds {} megapixel limit",
            w,
            h,
            MAX_PIXELS / 1_000_000
        ));
    }

    let mut dec_reader = ImageReader::with_format(Cursor::new(bytes), format);
    dec_reader.limits(image_limits());
    dec_reader
        .decode()
        .map_err(|e| format!("image decode failed: {e}"))
}

/// One still picture of a GIF. The site and the launcher never show animations.
fn decode_gif_frame(bytes: &[u8], frame: u32) -> Result<DynamicImage, String> {
    let mut decoder =
        GifDecoder::new(Cursor::new(bytes)).map_err(|e| format!("invalid GIF: {e}"))?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_GIF_PIXELS {
        return Err(format!("GIF size {w}x{h} is not supported"));
    }
    decoder
        .set_limits(image_limits())
        .map_err(|e| format!("GIF is too large: {e}"))?;
    let picture = decoder
        .into_frames()
        .nth(frame as usize)
        .ok_or_else(|| format!("GIF has no frame {frame}"))?
        .map_err(|e| format!("GIF decode failed: {e}"))?;
    Ok(DynamicImage::ImageRgba8(picture.into_buffer()))
}

fn render_svg_icon(bytes: &[u8], size: u32) -> Result<RgbaImage, String> {
    if bytes.len() > MAX_SVG_BYTES {
        return Err(format!("SVG is over {MAX_SVG_BYTES} byte limit"));
    }
    // Text only: usvg would unpack a compressed SVG without a size limit.
    let text = std::str::from_utf8(bytes).map_err(|_| "SVG is not plain text".to_string())?;
    let opt = usvg::Options {
        resources_dir: None,
        ..Default::default()
    };
    // Never load a picture from inside an icon: the default would open local files.
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let tree =
        usvg::Tree::from_str(text, &opt, &resolvers).map_err(|e| format!("invalid SVG: {e}"))?;
    let svg_size = tree.size();
    let sw = svg_size.width();
    let sh = svg_size.height();
    if !sw.is_finite() || !sh.is_finite() || sw <= 0.0 || sh <= 0.0 {
        return Err("SVG has invalid dimensions".into());
    }
    let mut pixmap = tiny_skia::Pixmap::new(size, size)
        .ok_or_else(|| "failed to allocate SVG pixmap".to_string())?;
    let scale = (size as f32 / sw).min(size as f32 / sh);
    let tx = (size as f32 - sw * scale) * 0.5;
    let ty = (size as f32 - sh * scale) * 0.5;
    let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    let mut out = RgbaImage::new(size, size);
    for (dst, src) in out.pixels_mut().zip(pixmap.pixels()) {
        let c = src.demultiply();
        *dst = Rgba([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Ok(out)
}

fn fit_square_rgba(img: &DynamicImage, size: u32) -> RgbaImage {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let (nw, nh) = if w >= h {
        let nh = ((u64::from(h) * u64::from(size) + u64::from(w) / 2) / u64::from(w)).max(1) as u32;
        (size, nh)
    } else {
        let nw = ((u64::from(w) * u64::from(size) + u64::from(h) / 2) / u64::from(h)).max(1) as u32;
        (nw, size)
    };
    let resized = image::imageops::resize(&rgba, nw, nh, ResizeFilter::Lanczos3);
    let mut canvas = RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 0]));
    let ox = i64::from((size - nw) / 2);
    let oy = i64::from((size - nh) / 2);
    overlay(&mut canvas, &resized, ox, oy);
    canvas
}

fn encode_png_rgba(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut buf, CompressionType::Best, FilterType::Adaptive);
    encoder
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok(buf)
}

fn encode_jpeg_rgb(img: &image::RgbImage, quality: u8) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut buf, quality);
    encoder
        .encode_image(img)
        .map_err(|e| format!("JPEG encode failed: {e}"))?;
    Ok(buf)
}

fn has_transparency(img: &RgbaImage) -> bool {
    img.pixels().any(|p| p[3] < 255)
}

fn scale_to_fit(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if w <= max_w && h <= max_h {
        return (w, h);
    }
    let rw = f64::from(max_w) / f64::from(w);
    let rh = f64::from(max_h) / f64::from(h);
    let scale = rw.min(rh);
    let nw = ((f64::from(w) * scale).round() as u32).clamp(1, max_w);
    let nh = ((f64::from(h) * scale).round() as u32).clamp(1, max_h);
    (nw, nh)
}

fn process_icon(bytes: &[u8], is_svg: bool) -> Result<(Vec<u8>, Vec<u8>), String> {
    let (img96, img192) = if is_svg {
        (render_svg_icon(bytes, 96)?, render_svg_icon(bytes, 192)?)
    } else {
        let decoded = decode_raster(bytes)?;
        (
            fit_square_rgba(&decoded, 96),
            fit_square_rgba(&decoded, 192),
        )
    };
    let png96 = encode_png_rgba(&img96)?;
    if png96.len() > MAX_ICON_PNG_BYTES {
        return Err(format!(
            "96x96 icon PNG is {} bytes, over {} byte limit",
            png96.len(),
            MAX_ICON_PNG_BYTES
        ));
    }
    let png192 = encode_png_rgba(&img192)?;
    Ok((png96, png192))
}

struct ProcessedShot {
    full_png: Vec<u8>,
    full_w: u32,
    full_h: u32,
    web_bytes: Vec<u8>,
    web_ext: String,
    web_w: u32,
    web_h: u32,
    sm_bytes: Vec<u8>,
    sm_ext: String,
    sm_w: u32,
    sm_h: u32,
}

fn encode_site_variant(img: &RgbaImage, quality: u8) -> Result<(Vec<u8>, String), String> {
    if has_transparency(img) {
        Ok((encode_png_rgba(img)?, "png".into()))
    } else {
        let rgb = DynamicImage::ImageRgba8(img.clone()).to_rgb8();
        Ok((encode_jpeg_rgb(&rgb, quality)?, "jpg".into()))
    }
}

fn process_screenshot(bytes: &[u8], frame: Option<u32>) -> Result<ProcessedShot, String> {
    let decoded = match frame {
        Some(frame) => decode_gif_frame(bytes, frame)?,
        None => decode_raster(bytes)?,
    };
    let rgba = decoded.to_rgba8();
    let (orig_w, orig_h) = rgba.dimensions();

    // 1. Launcher PNG: <= 1280 wide, <= 2000 tall, <= 1 MB
    let (mut fw, mut fh) =
        scale_to_fit(orig_w, orig_h, MAX_SCREENSHOT_WIDTH, MAX_SCREENSHOT_HEIGHT);
    let mut full_png = Vec::new();
    let mut full_img = if (fw, fh) == (orig_w, orig_h) {
        rgba.clone()
    } else {
        image::imageops::resize(&rgba, fw, fh, ResizeFilter::Lanczos3)
    };
    for attempt in 0..6 {
        full_png = encode_png_rgba(&full_img)?;
        if full_png.len() <= MAX_SCREENSHOT_BYTES {
            break;
        }
        if attempt == 5 || fw <= 320 {
            return Err(format!(
                "screenshot PNG remains {} bytes after downscaling",
                full_png.len()
            ));
        }
        let next_w = ((f64::from(fw) * 0.82).round() as u32).max(320);
        let next_h =
            ((u64::from(fh) * u64::from(next_w) + u64::from(fw) / 2) / u64::from(fw)).max(1) as u32;
        fw = next_w;
        fh = next_h;
        full_img = image::imageops::resize(&rgba, fw, fh, ResizeFilter::Lanczos3);
    }

    // 2. Site full-width image: JPEG (or PNG if transparent), <= 1280 wide, <= 1 MB
    let (ww, wh) = scale_to_fit(orig_w, orig_h, MAX_SCREENSHOT_WIDTH, MAX_SCREENSHOT_HEIGHT);
    let web_img = if (ww, wh) == (fw, fh) {
        full_img.clone()
    } else if (ww, wh) == (orig_w, orig_h) {
        rgba.clone()
    } else {
        image::imageops::resize(&rgba, ww, wh, ResizeFilter::Lanczos3)
    };
    let (web_bytes, web_ext) = encode_site_variant(&web_img, 84)?;
    if web_bytes.len() > MAX_SCREENSHOT_BYTES {
        return Err(format!(
            "web screenshot is {} bytes, over {} byte limit",
            web_bytes.len(),
            MAX_SCREENSHOT_BYTES
        ));
    }

    // 3. List thumbnail: about 640 wide
    let (sw, sh) = scale_to_fit(orig_w, orig_h, THUMB_WIDTH, MAX_SCREENSHOT_HEIGHT);
    let sm_img = if (sw, sh) == (ww, wh) {
        web_img
    } else {
        image::imageops::resize(&rgba, sw, sh, ResizeFilter::Lanczos3)
    };
    let (sm_bytes, sm_ext) = encode_site_variant(&sm_img, 80)?;

    Ok(ProcessedShot {
        full_png,
        full_w: fw,
        full_h: fh,
        web_bytes,
        web_ext,
        web_w: ww,
        web_h: wh,
        sm_bytes,
        sm_ext,
        sm_w: sw,
        sm_h: sh,
    })
}

fn ensure_icon(
    agent: &ureq::Agent,
    cache_root: &Path,
    repo: &str,
    commit: &str,
    icon_path: &str,
) -> Result<(PathBuf, PathBuf), String> {
    let key = cache_key(repo, commit, icon_path);
    let dir = cache_root.join(&key);
    let p96 = dir.join("icon.png");
    let p192 = dir.join("icon-192.png");
    if p96.is_file() && p192.is_file() {
        return Ok((dir.join("icon.png"), dir.join("icon-192.png")));
    }

    let url = raw_github_url(repo, commit, icon_path);
    let raw = download_bytes(agent, &url)?;
    let is_svg = Path::new(icon_path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    let (png96, png192) = process_icon(&raw, is_svg)?;

    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    fs::write(&p96, &png96).map_err(|e| e.to_string())?;
    fs::write(&p192, &png192).map_err(|e| e.to_string())?;
    Ok((p96, p192))
}

fn ensure_screenshot(
    agent: &ureq::Agent,
    cache_root: &Path,
    repo: &str,
    commit: &str,
    shot: &MediaScreenshot,
) -> Result<(PathBuf, ShotCacheMeta), String> {
    let key = shot_cache_key(repo, commit, shot);
    let dir = cache_root.join(&key);
    let meta_path = dir.join("meta.json");
    let full_path = dir.join("full.png");
    if meta_path.is_file() && full_path.is_file() {
        if let Ok(bytes) = fs::read(&meta_path) {
            if let Ok(meta) = serde_json::from_slice::<ShotCacheMeta>(&bytes) {
                let web_path = dir.join(format!("web.{}", meta.web_ext));
                let sm_path = dir.join(format!("sm.{}", meta.sm_ext));
                if web_path.is_file() && sm_path.is_file() {
                    return Ok((dir, meta));
                }
            }
        }
    }

    let url = raw_github_url(repo, commit, &shot.path);
    let raw = download_bytes(agent, &url)?;
    let shot = process_screenshot(&raw, shot.frame)?;
    let meta = ShotCacheMeta {
        full_w: shot.full_w,
        full_h: shot.full_h,
        web_ext: shot.web_ext.clone(),
        web_w: shot.web_w,
        web_h: shot.web_h,
        sm_ext: shot.sm_ext.clone(),
        sm_w: shot.sm_w,
        sm_h: shot.sm_h,
    };

    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    fs::write(&full_path, &shot.full_png).map_err(|e| e.to_string())?;
    fs::write(dir.join(format!("web.{}", shot.web_ext)), &shot.web_bytes)
        .map_err(|e| e.to_string())?;
    fs::write(dir.join(format!("sm.{}", shot.sm_ext)), &shot.sm_bytes)
        .map_err(|e| e.to_string())?;
    fs::write(
        &meta_path,
        serde_json::to_vec(&meta).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok((dir, meta))
}

/// Checks once per repository and commit, then remembers the result in the cache.
fn ensure_commit_origin(cache_root: &Path, repo: &str, commit: &str) -> Result<(), String> {
    let marker = cache_root.join(format!("{}.commit", cache_key(repo, commit, "")));
    if marker.is_file() {
        return Ok(());
    }
    let token = std::env::var("GITHUB_TOKEN").ok();
    check_commit_origin(repo, commit, token.as_deref())?;
    fs::write(&marker, b"").map_err(|e| e.to_string())
}

fn process_app_media(
    agent: &ureq::Agent,
    cache_root: &Path,
    dist_root: &Path,
    app: &App,
    media: &Media,
) -> Option<AppMediaCache> {
    let dist_app_dir = dist_root.join("media").join(&app.id);
    if dist_app_dir.exists() {
        let _ = fs::remove_dir_all(&dist_app_dir);
    }
    if let Err(err) = ensure_commit_origin(cache_root, &app.repo, &media.commit) {
        eprintln!("warning: {}: pictures skipped: {err}", app.id);
        return None;
    }

    let mut live_icon = None;
    let mut site_icon = None;
    if let Some(icon_path) = &media.icon {
        match ensure_icon(agent, cache_root, &app.repo, &media.commit, icon_path) {
            Ok((p96, p192)) => {
                if let Err(err) = fs::create_dir_all(&dist_app_dir) {
                    eprintln!("warning: {}: cannot create media dir: {err}", app.id);
                    return None;
                }
                let dist_96 = dist_app_dir.join("icon.png");
                let dist_192 = dist_app_dir.join("icon-192.png");
                match (
                    fs::read(&p96),
                    fs::copy(&p96, &dist_96),
                    fs::copy(&p192, &dist_192),
                ) {
                    (Ok(bytes96), Ok(_), Ok(_)) => {
                        let key = cache_key(&app.repo, &media.commit, icon_path);
                        live_icon = Some(LiveMediaFile {
                            path: format!("media/{}/icon.png", app.id),
                            width: 96,
                            height: 96,
                            sha256: sha256_hex(&bytes96),
                            size: bytes96.len() as u64,
                        });
                        site_icon = Some(SiteImageRef {
                            cache_rel: format!("{key}/icon-192.png"),
                            dist_rel: format!("media/{}/icon-192.png", app.id),
                            width: 192,
                            height: 192,
                        });
                    }
                    (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
                        eprintln!("warning: {}: failed to stage icon: {e}", app.id);
                    }
                }
            }
            Err(err) => {
                eprintln!("warning: {}: icon '{}' failed: {err}", app.id, icon_path);
            }
        }
    }

    let mut live_shots = Vec::new();
    let mut site_shots = Vec::new();
    for (idx, shot) in media.screenshots.iter().enumerate() {
        let num = idx + 1;
        match ensure_screenshot(agent, cache_root, &app.repo, &media.commit, shot) {
            Ok((dir, meta)) => {
                if let Err(err) = fs::create_dir_all(&dist_app_dir) {
                    eprintln!("warning: {}: cannot create media dir: {err}", app.id);
                    break;
                }
                let src_full = dir.join("full.png");
                let src_web = dir.join(format!("web.{}", meta.web_ext));
                let src_sm = dir.join(format!("sm.{}", meta.sm_ext));

                let dist_full_rel = format!("media/{}/{}.png", app.id, num);
                let dist_web_rel = format!("media/{}/{}-web.{}", app.id, num, meta.web_ext);
                let dist_sm_rel = format!("media/{}/{}-sm.{}", app.id, num, meta.sm_ext);

                match (
                    fs::read(&src_full),
                    fs::copy(&src_full, dist_root.join(&dist_full_rel)),
                    fs::copy(&src_web, dist_root.join(&dist_web_rel)),
                    fs::copy(&src_sm, dist_root.join(&dist_sm_rel)),
                ) {
                    (Ok(full_bytes), Ok(_), Ok(_), Ok(_)) => {
                        let key = shot_cache_key(&app.repo, &media.commit, shot);
                        let source = github_blob_url(&app.repo, &media.commit, &shot.path);
                        live_shots.push(LiveScreenshot {
                            path: dist_full_rel.clone(),
                            width: meta.full_w,
                            height: meta.full_h,
                            sha256: sha256_hex(&full_bytes),
                            size: full_bytes.len() as u64,
                            alt: shot.alt.clone(),
                            source: source.clone(),
                        });
                        site_shots.push(SiteScreenshotRef {
                            launcher_cache_rel: format!("{key}/full.png"),
                            launcher_dist_rel: dist_full_rel,
                            web_cache_rel: format!("{key}/web.{}", meta.web_ext),
                            web_dist_rel: dist_web_rel,
                            web_width: meta.web_w,
                            web_height: meta.web_h,
                            thumb_cache_rel: format!("{key}/sm.{}", meta.sm_ext),
                            thumb_dist_rel: dist_sm_rel,
                            thumb_width: meta.sm_w,
                            thumb_height: meta.sm_h,
                            alt: shot.alt.clone(),
                            source,
                        });
                    }
                    (Err(e), _, _, _)
                    | (_, Err(e), _, _)
                    | (_, _, Err(e), _)
                    | (_, _, _, Err(e)) => {
                        eprintln!(
                            "warning: {}: failed to stage screenshot '{}': {e}",
                            app.id, shot.path
                        );
                    }
                }
            }
            Err(err) => {
                eprintln!(
                    "warning: {}: screenshot '{}' failed: {err}",
                    app.id, shot.path
                );
            }
        }
    }

    if live_icon.is_none() && live_shots.is_empty() {
        return None;
    }

    Some(AppMediaCache {
        repo: app.repo.clone(),
        commit: media.commit.clone(),
        icon_source_path: media.icon.clone(),
        screenshot_sources: media.screenshots.clone(),
        live: LiveMedia {
            icon: live_icon,
            screenshots: live_shots,
        },
        site_icon,
        site_screenshots: site_shots,
    })
}

pub fn entry_matches(entry: &AppMediaCache, app: &App) -> bool {
    let Some(media) = &app.media else {
        return false;
    };
    entry.repo == app.repo
        && entry.commit == media.commit
        && entry.icon_source_path == media.icon
        && entry.screenshot_sources == media.screenshots
}

pub fn copy_entry_to_dist(entry: &AppMediaCache, cache_root: &Path, dist_root: &Path) -> bool {
    if let Some(icon) = &entry.site_icon {
        let dst = dist_root.join(&icon.dist_rel);
        if let Some(parent) = dst.parent() {
            if fs::create_dir_all(parent).is_err() {
                return false;
            }
        }
        if !dst.is_file() && fs::copy(cache_root.join(&icon.cache_rel), &dst).is_err() {
            return false;
        }
    }
    if let Some(live_icon) = &entry.live.icon {
        if let Some(icon) = &entry.site_icon {
            let key_dir = Path::new(&icon.cache_rel)
                .parent()
                .unwrap_or_else(|| Path::new(""));
            let dst = dist_root.join(&live_icon.path);
            if let Some(parent) = dst.parent() {
                if fs::create_dir_all(parent).is_err() {
                    return false;
                }
            }
            if !dst.is_file() && fs::copy(cache_root.join(key_dir).join("icon.png"), &dst).is_err()
            {
                return false;
            }
        }
    }
    for shot in &entry.site_screenshots {
        for (c_rel, d_rel) in [
            (&shot.launcher_cache_rel, &shot.launcher_dist_rel),
            (&shot.web_cache_rel, &shot.web_dist_rel),
            (&shot.thumb_cache_rel, &shot.thumb_dist_rel),
        ] {
            let dst = dist_root.join(d_rel);
            if let Some(parent) = dst.parent() {
                if fs::create_dir_all(parent).is_err() {
                    return false;
                }
            }
            if !dst.is_file() && fs::copy(cache_root.join(c_rel), &dst).is_err() {
                return false;
            }
        }
    }
    true
}

pub fn run(dir: &Path) -> Result<(), String> {
    let apps = read_dir(dir)?;
    let cache_root = Path::new(".cache/media");
    let dist_root = Path::new("dist");
    fs::create_dir_all(cache_root).map_err(|e| e.to_string())?;
    fs::create_dir_all(dist_root).map_err(|e| e.to_string())?;

    let agent = crate::http::agent("oxideshelf-media/0.1", Duration::from_secs(20), 2);

    let mut manifest = MediaManifest::default();
    let mut ready = 0usize;
    for app in &apps {
        let Some(media) = &app.media else {
            continue;
        };
        if let Some(entry) = process_app_media(&agent, cache_root, dist_root, app, media) {
            ready += 1;
            manifest.apps.insert(app.id.clone(), entry);
        }
    }

    fs::write(
        ".cache/media.json",
        serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!("prepared media for {ready} apps");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_renders_without_external_files() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64">
            <image href="file:///etc/passwd" width="64" height="64"/>
            <image href="https://example.com/evil.png" width="64" height="64"/>
            <rect x="8" y="8" width="48" height="48" rx="8" fill="#9a4324"/>
        </svg>"##;
        let (p96, p192) = process_icon(svg, true).unwrap();
        assert!(p96.len() <= MAX_ICON_PNG_BYTES);
        let d96 = image::load_from_memory(&p96).unwrap();
        let d192 = image::load_from_memory(&p192).unwrap();
        assert_eq!((d96.width(), d96.height()), (96, 96));
        assert_eq!((d192.width(), d192.height()), (192, 192));
        // Transparent corners kept
        assert_eq!(d96.to_rgba8().get_pixel(0, 0)[3], 0);
        // Center rect painted
        assert_eq!(
            d96.to_rgba8().get_pixel(48, 48),
            &Rgba([0x9a, 0x43, 0x24, 255])
        );
    }

    #[test]
    fn svg_never_loads_local_files_or_embedded_pictures() {
        // An opaque red SVG picture, so that loading it would show in the result.
        let red = br##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="#ff0000"/></svg>"##.to_vec();
        let dir = std::env::temp_dir().join(format!("oxideshelf-svg-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("red.svg");
        fs::write(&file, &red).unwrap();
        let data = {
            const T: &[u8; 64] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut out = String::new();
            for c in red.chunks(3) {
                let n = (c[0] as u32) << 16
                    | (*c.get(1).unwrap_or(&0) as u32) << 8
                    | *c.get(2).unwrap_or(&0) as u32;
                for i in 0..4 {
                    if i <= c.len() {
                        out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
                    } else {
                        out.push('=');
                    }
                }
            }
            format!("data:image/svg+xml;base64,{out}")
        };
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="64" height="64">
                <image href="{}" width="64" height="32"/>
                <image xlink:href="file://{}" x="0" y="32" width="32" height="32"/>
                <image href="red.svg" x="32" y="32" width="32" height="32"/>
                <image href="{data}" x="32" y="0" width="32" height="32"/>
            </svg>"##,
            file.display(),
            file.display()
        );
        let (p96, _) = process_icon(svg.as_bytes(), true).unwrap();
        let px = image::load_from_memory(&p96).unwrap().to_rgba8();
        fs::remove_dir_all(&dir).ok();
        assert!(
            px.pixels().all(|p| p[3] == 0),
            "an icon must not load pictures"
        );
    }

    #[test]
    fn compressed_or_oversized_svg_is_rejected() {
        let gzip = [0x1f, 0x8b, 0x08, 0, 0, 0, 0, 0, 0, 3];
        assert!(process_icon(&gzip, true).is_err());
        assert!(process_icon(&vec![b' '; MAX_SVG_BYTES + 1], true).is_err());
    }

    #[test]
    fn gif_gives_the_chosen_still_picture() {
        use image::{codecs::gif::GifEncoder, Frame};
        let mut gif = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut gif);
            for color in [[255, 0, 0, 255], [0, 0, 255, 255]] {
                encoder
                    .encode_frame(Frame::new(RgbaImage::from_pixel(40, 20, Rgba(color))))
                    .unwrap();
            }
        }
        let picture = decode_gif_frame(&gif, 1).unwrap().to_rgba8();
        assert_eq!(picture.dimensions(), (40, 20));
        assert_eq!(picture.get_pixel(5, 5), &Rgba([0, 0, 255, 255]));
        assert!(decode_gif_frame(&gif, 2).is_err());
        assert!(process_screenshot(&gif, None).is_err());
        assert!(process_icon(&gif, false).is_err());
    }

    #[test]
    fn raster_icon_preserves_alpha_and_resizes() {
        let mut img = RgbaImage::from_pixel(256, 128, Rgba([0, 0, 0, 0]));
        for y in 16..112 {
            for x in 32..224 {
                img.put_pixel(x, y, Rgba([30, 120, 210, 255]));
            }
        }
        let raw = encode_png_rgba(&img).unwrap();
        let (p96, p192) = process_icon(&raw, false).unwrap();
        let d96 = image::load_from_memory(&p96).unwrap();
        let d192 = image::load_from_memory(&p192).unwrap();
        assert_eq!((d96.width(), d96.height()), (96, 96));
        assert_eq!((d192.width(), d192.height()), (192, 192));
        assert_eq!(d96.to_rgba8().get_pixel(0, 0)[3], 0);
    }

    #[test]
    fn screenshot_resizes_strips_metadata_and_creates_thumb() {
        let mut img = image::RgbImage::new(2000, 1000);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = image::Rgb([(x % 256) as u8, (y % 256) as u8, 120]);
        }
        // Encode JPEG with fake EXIF APP1 segment
        let mut jpg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpg, 90)
            .encode_image(&img)
            .unwrap();
        let mut with_exif = Vec::new();
        with_exif.extend_from_slice(&jpg[..2]);
        let payload = b"Exif\0\0FAKE_SECRET_METADATA";
        let len = (payload.len() + 2) as u16;
        with_exif.extend_from_slice(&[0xFF, 0xE1]);
        with_exif.extend_from_slice(&len.to_be_bytes());
        with_exif.extend_from_slice(payload);
        with_exif.extend_from_slice(&jpg[2..]);

        let shot = process_screenshot(&with_exif, None).unwrap();
        assert_eq!((shot.full_w, shot.full_h), (1280, 640));
        assert_eq!((shot.web_w, shot.web_h), (1280, 640));
        assert_eq!((shot.sm_w, shot.sm_h), (640, 320));
        assert_eq!(shot.web_ext, "jpg");
        assert_eq!(shot.sm_ext, "jpg");
        assert!(shot.full_png.len() <= MAX_SCREENSHOT_BYTES);
        assert!(!shot.web_bytes.windows(4).any(|w| w == b"Exif"));
        assert!(!shot.sm_bytes.windows(4).any(|w| w == b"Exif"));
    }

    #[test]
    fn rejects_non_https_and_bad_hosts() {
        assert!(allowed_response_url(
            "https://raw.githubusercontent.com/owner/repo/abc/img.png"
        ));
        for bad in [
            "http://raw.githubusercontent.com/a",
            "https://evil.example.com/a.png",
            "https://evil.example.com?.githubusercontent.com/a.png",
            "https://evil.example.com#.githubusercontent.com/a.png",
            "https://evil.example.com\\.githubusercontent.com/a.png",
            "https://user@raw.githubusercontent.com/a.png",
            "https://raw.githubusercontent.com:443/a.png",
            "https://.githubusercontent.com/a.png",
        ] {
            assert!(!allowed_response_url(bad), "{bad}");
        }
    }
}
