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

use pixelforge_core::generate::{self, LedgerEntry, Provenance, Request};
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
    /// Generate; `source` is the sprite to animate (for [`Request::Animate`]).
    fn generate(&self, req: &Request, name: &str, source: Option<&Sprite>, palette: Option<&[Rgba]>, progress: &mut dyn Progress) -> Result<Generated>;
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
    let settings = generate::Settings::load(workspace_dir);
    let palette = match style.as_ref().map(|s| s.colors()).transpose()? {
        Some(c) if !c.is_empty() => Some(c),
        _ if settings.use_project_palette => pixelforge_core::pixelize::presets::project_palette(workspace_dir).ok().flatten(),
        _ => None,
    };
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
    let result = provider.generate(&sent, name, source.as_ref(), palette.as_deref(), progress);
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
