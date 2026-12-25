//! Generating pixel art with AI services, into a pixelforge workspace.
//!
//! [`run`] is the whole job: check the request, read the balance, generate, convert (via
//! `pixelforge_core::generate::convert`), read the balance again, save the sprite with its
//! provenance, and log what it cost. Providers talk HTTP through a [`Transport`], so tests use a
//! fake one and never spend anything.
//!
//! The API key comes from `PIXELLAB_API_KEY` or `~/.config/pixelforge/pixellab_key`. It is only
//! ever sent to the provider's own API host, and never appears in errors, logs or files.

pub mod pixellab;

use std::path::{Path, PathBuf};
use std::time::Duration;

use pixelforge_core::generate::{self, LedgerEntry, Provenance, Quality, Request};
use pixelforge_core::pixelize::RgbaImage;
use pixelforge_core::{Rgba, Sprite, workspace};
use serde_json::Value;

pub use pixellab::PixelLab;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("no PixelLab API key: set PIXELLAB_API_KEY or put the key in ~/.config/pixelforge/pixellab_key")]
    NoKey,
    #[error("{provider} said {status}: {message}")]
    Http { provider: String, status: u16, message: String },
    #[error("network: {0}")]
    Network(String),
    #[error("{0}")]
    Failed(String),
    #[error("stopped")]
    Cancelled,
    #[error(transparent)]
    Core(#[from] pixelforge_core::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// HTTP as the providers need it. `get` of a full URL never carries credentials unless it is
/// the provider's own API.
pub trait Transport: Send + Sync {
    /// GET a path under the API (authenticated) or a full URL (as is).
    fn get(&self, path_or_url: &str) -> Result<Vec<u8>>;
    /// POST JSON to a path under the API; returns the JSON reply.
    fn post(&self, path: &str, body: &Value) -> Result<Value>;
}

/// The real thing: HTTPS with ureq.
pub struct Http {
    base: String,
    key: String,
    provider: String,
    agent: ureq::Agent,
}

impl Http {
    pub fn new(base: &str, key: String, provider: &str) -> Http {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(300)))
            .http_status_as_error(false)
            .user_agent("pixelforge")
            .build()
            .into();
        Http { base: base.trim_end_matches('/').to_string(), key, provider: provider.to_string(), agent }
    }

    fn check(&self, status: u16, body: Vec<u8>) -> Result<Vec<u8>> {
        if (200..300).contains(&status) {
            return Ok(body);
        }
        // FastAPI errors: {"detail": "..."} or {"detail": [{"msg": ...}]}.
        let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let message = match &v["detail"] {
            Value::String(s) => s.clone(),
            Value::Array(a) => a.iter().filter_map(|e| e["msg"].as_str()).collect::<Vec<_>>().join("; "),
            _ => String::from_utf8_lossy(&body).chars().take(300).collect(),
        };
        Err(Error::Http { provider: self.provider.clone(), status, message: message.replace(&self.key, "***") })
    }
}

impl Http {
    fn get_once(&self, path_or_url: &str) -> Result<Vec<u8>> {
        let ours = !path_or_url.contains("://");
        let url = if ours { format!("{}{}", self.base, path_or_url) } else { path_or_url.to_string() };
        let mut req = self.agent.get(&url);
        if ours {
            req = req.header("Authorization", &format!("Bearer {}", self.key));
        }
        let mut resp = req.call().map_err(|e| Error::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().with_config().limit(200 << 20).read_to_vec().map_err(|e| Error::Network(e.to_string()))?;
        self.check(status, body)
    }
}

impl Transport for Http {
    /// Downloads change nothing, so server errors and dropped connections are retried (a few
    /// times, waiting longer each time). Posts are never retried: they can spend generations.
    fn get(&self, path_or_url: &str) -> Result<Vec<u8>> {
        let mut wait = Duration::from_secs(2);
        for _ in 0..4 {
            match self.get_once(path_or_url) {
                Err(Error::Network(_)) | Err(Error::Http { status: 500.., .. }) => {
                    std::thread::sleep(wait);
                    wait *= 2;
                }
                r => return r,
            }
        }
        self.get_once(path_or_url)
    }

    fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let url = format!("{}{}", self.base, path);
        let mut resp = self
            .agent
            .post(&url)
            .header("Authorization", &format!("Bearer {}", self.key))
            .header("Content-Type", "application/json")
            .send(serde_json::to_string(body).map_err(pixelforge_core::Error::from)?)
            .map_err(|e| Error::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        let bytes = resp.body_mut().with_config().limit(200 << 20).read_to_vec().map_err(|e| Error::Network(e.to_string()))?;
        let bytes = self.check(status, bytes)?;
        serde_json::from_slice(&bytes).map_err(|e| Error::Failed(format!("{} sent something that isn't JSON: {e}", self.provider)))
    }
}

/// The PixelLab key: `PIXELLAB_API_KEY`, else `~/.config/pixelforge/pixellab_key`.
pub fn pixellab_key() -> Result<String> {
    if let Ok(k) = std::env::var("PIXELLAB_API_KEY")
        && !k.trim().is_empty()
    {
        return Ok(k.trim().to_string());
    }
    let home = std::env::var_os("HOME").ok_or(Error::NoKey)?;
    let p = PathBuf::from(home).join(".config/pixelforge/pixellab_key");
    match std::fs::read_to_string(p) {
        Ok(k) if !k.trim().is_empty() => Ok(k.trim().to_string()),
        _ => Err(Error::NoKey),
    }
}

/// What the account has left.
#[derive(Clone, Debug, PartialEq)]
pub struct Balance {
    pub generations: f64,
    pub total: f64,
    pub plan: String,
    pub usd: f64,
}

/// A finished generation, before it is saved.
pub struct Generated {
    pub sprite: Sprite,
    /// The provider's ids for what it made.
    pub ids: Value,
    /// Every candidate when the provider made a set to pick from (the sprite is one of them).
    pub candidates: Vec<RgbaImage>,
}

/// Progress messages and a way to stop.
pub trait Progress {
    fn say(&mut self, message: &str);
    fn cancelled(&self) -> bool {
        false
    }
}

impl<F: FnMut(&str)> Progress for F {
    fn say(&mut self, message: &str) {
        self(message)
    }
}

/// An AI art service.
pub trait Provider {
    /// Short id stored in provenance, e.g. "pixellab".
    fn id(&self) -> &str;
    fn balance(&self) -> Result<Balance>;
    /// Generate; `source` is the sprite to animate (for [`Request::Animate`]) or the tileset to
    /// add to, `style` a picture of the assets to copy the look of (`style_from`).
    fn generate(&self, req: &Request, name: &str, source: Option<&Sprite>, palette: Option<&[Rgba]>, style: Option<&RgbaImage>, progress: &mut dyn Progress) -> Result<Generated>;
}

/// Where a run saved its result and what it cost.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub path: PathBuf,
    pub name: String,
    pub estimate: f64,
    pub used: Option<f64>,
    pub left: Option<f64>,
    /// What the automatic checks found (the asset is then tagged `needs-fix`).
    pub checks: Vec<String>,
}

/// Generate `req` into the workspace as sprite `name`: the whole job, logged in the workspace's
/// spending ledger whether it works or not. Refuses before spending if the name is taken.
pub fn run(provider: &dyn Provider, workspace_dir: &Path, name: &str, req: &Request, progress: &mut dyn Progress) -> Result<Report> {
    req.validate()?;
    pixelforge_core::assets::check_name(name)?;
    let path = workspace::sprite_path(workspace_dir, name);
    let adding = match req {
        Request::Tileset { into: Some(t), .. } => Some(t.clone()),
        _ => None,
    };
    if let Some(t) = &adding {
        if t != name {
            return Err(Error::Invalid(format!("adding a terrain saves into {t}, not {name}")));
        }
    } else if path.exists() {
        return Err(Error::Invalid(format!("{name} already exists; pick another name")));
    }
    let source = match req {
        Request::Animate { sprite, .. } => Some(workspace::load_sprite(workspace_dir, sprite)?),
        Request::Tileset { into: Some(t), terrain_name, .. } => {
            let s = workspace::load_sprite(workspace_dir, t)?;
            if s.terrains.iter().any(|x| &x.name == terrain_name) {
                return Err(Error::Invalid(format!("{t} already has a terrain called {terrain_name}")));
            }
            Some(s)
        }
        _ => None,
    };
    let style = generate::style::Style::load(workspace_dir)?;
    let palette = palette_for(workspace_dir, style.as_ref())?;
    let look = style_picture(workspace_dir, req)?;
    // An added terrain is described on the tileset's own base.
    let mut full = req.clone();
    if let (Request::Tileset { base, into: Some(_), .. }, Some(src)) = (&mut full, &source)
        && base.trim().is_empty()
        && let Some(Request::Tileset { base: first, .. }) = Provenance::of(src).map(|p| p.request)
    {
        *base = first;
    }
    let sent = style.as_ref().map_or_else(|| full.clone(), |s| s.apply(&full));
    progress.say("Checking the balance");
    let before = provider.balance()?;
    let estimate = req.estimate();
    if before.generations < estimate {
        return Err(Error::Invalid(format!("this needs about {estimate} generations and {} are left", before.generations.floor())));
    }
    let result = provider.generate(&sent, name, source.as_ref(), palette.as_deref(), look.as_ref(), progress);
    // The balance can take a few seconds to catch up: if a finished run seems free, look again.
    let mut after = provider.balance().ok();
    if result.is_ok() && after.as_ref().is_some_and(|a| a.generations >= before.generations) {
        std::thread::sleep(Duration::from_secs(3));
        after = provider.balance().ok().or(after);
    }
    let used = after.as_ref().map(|a| ((before.generations - a.generations) * 100.0).round() / 100.0);
    let left = after.as_ref().map(|a| a.generations);
    let mut entry = LedgerEntry { time: generate::now(), provider: provider.id().into(), mode: req.mode().into(), name: name.into(), estimate, used, left, error: None };
    match result {
        Ok(mut g) => {
            g.sprite.name = name.to_string();
            let p = Provenance { provider: provider.id().into(), request: req.clone(), ids: g.ids, used, time: entry.time, style: style.as_ref().map(|s| s.name.clone()).filter(|n| !n.is_empty()), checks: generate::check::check(&g.sprite, req), added: Vec::new() };
            let checks = p.checks.clone();
            // A terrain added to a tileset is recorded on the tileset's own provenance.
            let p = match source.as_ref().filter(|_| adding.is_some()).and_then(Provenance::of) {
                Some(mut first) => {
                    first.added.push(p);
                    first
                }
                None => p,
            };
            generate::stamp(&mut g.sprite, &p);
            if !checks.is_empty() {
                let mut meta = pixelforge_core::assets::Meta::of(&g.sprite.extra);
                meta.add_tag(generate::check::FLAG);
                meta.store(&mut g.sprite.extra);
            }
            g.sprite.save(&path)?;
            save_candidates(workspace_dir, name, &g.candidates)?;
            generate::log(workspace_dir, &entry)?;
            Ok(Report { path, name: name.into(), estimate, used, left, checks })
        }
        Err(e) => {
            entry.error = Some(e.to_string());
            generate::log(workspace_dir, &entry)?;
            Err(e)
        }
    }
}

/// The colours results are locked to: the style's palette, else the project palette (if the
/// settings allow it).
pub fn palette_for(workspace_dir: &Path, style: Option<&generate::style::Style>) -> Result<Option<Vec<Rgba>>> {
    let settings = generate::Settings::load(workspace_dir);
    Ok(match style.map(|s| s.colors()).transpose()? {
        Some(c) if !c.is_empty() => Some(c),
        _ if settings.use_project_palette => pixelforge_core::pixelize::presets::project_palette(workspace_dir).ok().flatten(),
        _ => None,
    })
}

/// A sprite's first frame, cropped to what is drawn.
fn first_frame(s: &Sprite) -> Option<RgbaImage> {
    if s.frame_count() == 0 {
        return None;
    }
    let img = pixelforge_render::composite(s, 0, None);
    let (mut x0, mut y0, mut x1, mut y1) = (img.width, img.height, 0, 0);
    for y in 0..img.height {
        for x in 0..img.width {
            if img.pixel(x, y)[3] > 0 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x0 >= x1 {
        return None;
    }
    RgbaImage::from_raw(img.width, img.height, img.data).ok().map(|i| i.crop(x0, y0, x1 - x0, y1 - y0))
}

/// The assets in `names` side by side (bottom-aligned, wrapping at 512 px), as one picture.
pub fn style_sheet(images: &[RgbaImage]) -> RgbaImage {
    const GAP: usize = 2;
    const WRAP: usize = 512;
    let mut rows: Vec<Vec<&RgbaImage>> = vec![Vec::new()];
    let mut w = 0;
    for img in images {
        if w > 0 && w + GAP + img.width > WRAP {
            rows.push(Vec::new());
            w = 0;
        }
        w += if w > 0 { GAP } else { 0 } + img.width;
        rows.last_mut().expect("a row").push(img);
    }
    let row_w = |r: &Vec<&RgbaImage>| r.iter().map(|i| i.width).sum::<usize>() + GAP * r.len().saturating_sub(1);
    let row_h = |r: &Vec<&RgbaImage>| r.iter().map(|i| i.height).max().unwrap_or(0);
    let width = rows.iter().map(row_w).max().unwrap_or(1).clamp(1, 1024);
    let height = (rows.iter().map(row_h).sum::<usize>() + GAP * rows.len().saturating_sub(1)).clamp(1, 1024);
    let mut out = RgbaImage::new(width, height);
    let mut top = 0;
    for r in &rows {
        let (h, mut left) = (row_h(r), 0);
        for img in r {
            for y in 0..img.height {
                for x in 0..img.width {
                    let (ox, oy) = (left + x, top + h - img.height + y);
                    if ox < width && oy < height {
                        out.put(ox, oy, img.pixel(x, y));
                    }
                }
            }
            left += img.width + GAP;
        }
        top += h + GAP;
    }
    out
}

/// The picture of the assets a request copies the look of (`style_from`), checked before
/// anything is spent. Flash needs a picture that fits inside its canvas, so it takes the first
/// reference that does; pro images and tilesets take all of them side by side.
pub fn style_picture(workspace_dir: &Path, req: &Request) -> Result<Option<RgbaImage>> {
    let (names, quality, canvas) = match req {
        Request::Image { style_from, quality, width, height, .. } => (style_from, *quality, Some((*width as usize, *height as usize))),
        Request::Tileset { style_from, quality, .. } => (style_from, *quality, None),
        _ => return Ok(None),
    };
    if names.is_empty() {
        return Ok(None);
    }
    let mut images = Vec::new();
    for n in names {
        let s = workspace::load_sprite(workspace_dir, n).map_err(|_| Error::Invalid(format!("style={n}: there's no sprite called {n} to copy the look of")))?;
        images.push((n, first_frame(&s).ok_or_else(|| Error::Invalid(format!("style={n}: {n} is empty")))?));
    }
    if let (Quality::Flash, Some((w, h))) = (quality, canvas) {
        return match images.iter().find(|(_, i)| i.width <= w && i.height <= h) {
            Some((_, i)) => Ok(Some(i.clone())),
            None => Err(Error::Invalid(format!("flash copies the look of one asset that fits inside its {w}×{h} canvas, and {} {} bigger; use pro, or a smaller asset", names.join(", "), if names.len() == 1 { "is" } else { "are all" }))),
        };
    }
    Ok(Some(style_sheet(&images.into_iter().map(|(_, i)| i).collect::<Vec<_>>())))
}

/// Where the candidates of a generated asset are kept.
pub fn candidates_dir(workspace_dir: &Path, name: &str) -> PathBuf {
    workspace_dir.join(".pixelforge").join("candidates").join(name)
}

/// The candidate pictures of an asset, in order (empty if it wasn't made as a set).
pub fn candidates(workspace_dir: &Path, name: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(candidates_dir(workspace_dir, name))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "png"))
        .collect();
    v.sort();
    v
}

/// Keep a new set of candidates; an older set for the same name goes to `.trash`.
fn save_candidates(workspace_dir: &Path, name: &str, images: &[RgbaImage]) -> Result<()> {
    let dir = candidates_dir(workspace_dir, name);
    if dir.exists() {
        let trash = workspace_dir.join(pixelforge_core::assets::TRASH).join("candidates");
        std::fs::create_dir_all(&trash)?;
        std::fs::rename(&dir, trash.join(format!("{name}.{}", generate::now())))?;
    }
    if images.is_empty() {
        return Ok(());
    }
    std::fs::create_dir_all(&dir)?;
    for (i, img) in images.iter().enumerate() {
        pixelforge_render::Image { width: img.width, height: img.height, data: img.data.clone() }.save_png(&dir.join(format!("{i:02}.png")))?;
    }
    Ok(())
}

/// The candidate the checks like best: the first with nothing flagged, else the first.
pub fn best_candidate(sprites: &[Sprite], req: &Request) -> usize {
    sprites.iter().position(|s| generate::check::check(s, req).is_empty()).unwrap_or(0)
}

/// Use candidate `index` of a generated asset instead of the one it has now: same name,
/// provenance and tags, new picture, checks run again.
pub fn pick(workspace_dir: &Path, name: &str, index: usize) -> Result<Report> {
    let path = workspace::sprite_path(workspace_dir, name);
    let mut old = workspace::load_sprite(workspace_dir, name)?;
    let mut prov = Provenance::of(&old).ok_or_else(|| Error::Invalid(format!("{name} wasn't generated")))?;
    let list = candidates(workspace_dir, name);
    let file = list.get(index).ok_or_else(|| Error::Invalid(format!("{name} has {} candidates (0 to {})", list.len(), list.len().saturating_sub(1))))?;
    let img = decode(&std::fs::read(file)?)?;
    let style = generate::style::Style::load(workspace_dir)?;
    let palette = palette_for(workspace_dir, style.as_ref())?;
    let mut s = generate::convert::image_sprite(name, &img, palette.as_deref());
    prov.checks = generate::check::check(&s, &prov.request);
    if let Some(o) = prov.ids.as_object_mut() {
        o.insert("picked".into(), Value::from(index));
    } else {
        prov.ids = serde_json::json!({"picked": index});
    }
    let mut meta = pixelforge_core::assets::Meta::of(&old.extra);
    meta.tags.retain(|t| t != generate::check::FLAG);
    if !prov.checks.is_empty() {
        meta.add_tag(generate::check::FLAG);
    }
    meta.store(&mut old.extra);
    s.extra = old.extra;
    generate::stamp(&mut s, &prov);
    s.save(&path)?;
    Ok(Report { path, name: name.into(), estimate: 0.0, used: Some(0.0), left: None, checks: prov.checks })
}

/// Decode a PNG (or JPEG/WebP) into the core's image type.
pub fn decode(bytes: &[u8]) -> Result<pixelforge_core::pixelize::RgbaImage> {
    let d = pixelforge_render::decode::decode(bytes)?;
    Ok(pixelforge_core::pixelize::RgbaImage::from_raw(d.image.width, d.image.height, d.image.data)?)
}

/// A suggested sprite name for a request that isn't taken yet.
pub fn suggest_name(workspace_dir: &Path, req: &Request) -> String {
    let base: String = match req {
        Request::Tileset { terrain_name, .. } => format!("{terrain_name}_tiles"),
        Request::Animate { sprite, tag, .. } => format!("{sprite}_{tag}"),
        Request::Image { prompt, .. } | Request::Character { prompt, .. } => {
            prompt.split_whitespace().filter(|w| w.len() > 2).take(2).collect::<Vec<_>>().join("_").to_lowercase()
        }
    };
    let base: String = base.chars().filter(|c| c.is_alphanumeric() || *c == '_').collect();
    let base = if base.is_empty() { "generated".to_string() } else { base };
    let mut name = base.clone();
    let mut n = 2;
    while workspace::sprite_path(workspace_dir, &name).exists() {
        name = format!("{base}_{n}");
        n += 1;
    }
    name
}
