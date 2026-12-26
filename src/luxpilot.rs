//! LuxPilot — AI message-aggregation & reply-assist copilot for Zalux (`zalux-r`).
//!
//! Design invariants:
//! - 100% Pure Rust, zero blocking on the GPUI UI thread (all HTTP/SQLite/file work runs on Tokio).
//! - Loopback-only (`127.0.0.1` / `::1` / `localhost`) for both outbound Real_estate calls and the
//!   optional bearer-authenticated localhost bridge server (`127.0.0.1:8766`).
//! - Zero plaintext message spools or tokens on disk: bearer secret lives in OS Keyring
//!   (`luxpilot_bearer_v1`), and missed-message backfill queries Zalux's encrypted SQLCipher DB.
//! - Anti-abuse: `ingest_room` is strictly passive read-only; `customer_chat` never auto-sends.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::prelude::*;
use gpui::{AnyElement, App, Entity, FontWeight, SharedString, Window, div};
use gpui_component::input::{Input, InputState};
use gpui_component::tooltip::Tooltip;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};

use crate::api::{self, Message, Thread};
use crate::app::{AppEvent, AppStore, chat_actions, copy_to_clipboard, spawn_bg};
use crate::i18n::{Lang, t};
use crate::ui::icons::{IconKind, icon};
use crate::ui::theme::{Palette, hexa};
use crate::ui::zoom::px;

pub const CONFIG_FILENAME: &str = "luxpilot.json";
pub const THREADS_CATALOG_FILENAME: &str = "luxpilot.threads.json";
pub const USER_AGENT: &str = "LuxPilot/0.1";
const BRIDGE_CHANNEL_CAP: usize = 256;
const DEDUP_CAP: usize = 512;
const MAX_RECALL_EVENTS: usize = 512;
const MAX_HTTP_HEADER_BYTES: usize = 16 * 1024;
const MAX_HTTP_BODY_BYTES: usize = 512 * 1024;
const MAX_SEND_TEXT_CHARS: usize = 4000;
const SEND_MIN_INTERVAL: Duration = Duration::from_millis(1500);
const SEND_MAX_PER_MIN: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RouteMode {
    IngestRoom,
    CustomerChat,
    #[default]
    Ignore,
}

impl RouteMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IngestRoom => "ingest_room",
            Self::CustomerChat => "customer_chat",
            Self::Ignore => "ignore",
        }
    }

    pub fn next_permission(self) -> Self {
        match self {
            Self::Ignore => Self::IngestRoom,
            Self::IngestRoom => Self::CustomerChat,
            Self::CustomerChat => Self::Ignore,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DefaultOneOnOneMode {
    #[default]
    Ignore,
    CustomerChat,
}

impl DefaultOneOnOneMode {
    fn to_route_mode(self) -> RouteMode {
        match self {
            Self::Ignore => RouteMode::Ignore,
            Self::CustomerChat => RouteMode::CustomerChat,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyLanguage {
    #[default]
    Vi,
    En,
    Auto,
}

impl ReplyLanguage {
    fn code(self, message: &str) -> &'static str {
        match self {
            Self::Vi => "vi",
            Self::En => "en",
            Self::Auto => {
                let message = message.to_lowercase();
                if message.chars().any(|ch| {
                    "ăâđêôơưàáãèéìíòóõùúý\u{0300}\u{0301}\u{0302}\u{0303}\u{0306}\u{0309}\u{031b}\u{0323}"
                        .contains(ch)
                        || ('\u{1ea0}'..='\u{1ef9}').contains(&ch)
                }) {
                    return "vi";
                }

                // shortcut: common English words only, upgrade if real chats need broader detection
                let english_words = [
                    "can", "could", "please", "would", "the", "is", "this", "you", "your",
                    "how", "what", "when", "where", "i", "need", "want", "property", "available",
                ];
                let words = message.split(|ch: char| !ch.is_ascii_alphabetic());
                if matches!(
                    message.trim_matches(|ch: char| !ch.is_ascii_alphabetic()),
                    "hello" | "thanks" | "thank you"
                ) || words
                    .filter(|word| english_words.contains(word))
                    .take(2)
                    .count()
                    == 2
                {
                    "en"
                } else {
                    "vi"
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GroupRoute {
    pub group_id: String,
    pub group_name: String,
    pub owner_label: String,
    pub source_tag: String,
    pub mode: RouteMode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LuxPilotConfig {
    pub enabled: bool,
    pub real_estate_base_url: String,
    pub bind_addr: String,
    pub default_1on1_mode: DefaultOneOnOneMode,
    pub reply_language: ReplyLanguage,
    pub ingest_include_self: bool,
    pub ingest_max_age_secs: u64,
    pub suggest_max_age_secs: u64,
    #[serde(default)]
    pub auto_read_labels: Vec<String>,
    #[serde(default)]
    pub auto_reply_labels: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub custom_instructions: String,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub customer_notes: HashMap<String, String>,
    pub routes: Vec<GroupRoute>,
}

impl Default for LuxPilotConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            real_estate_base_url: "http://127.0.0.1:8765".to_string(),
            bind_addr: "127.0.0.1:8766".to_string(),
            default_1on1_mode: DefaultOneOnOneMode::Ignore,
            reply_language: ReplyLanguage::Vi,
            ingest_include_self: false,
            ingest_max_age_secs: 86_400,
            suggest_max_age_secs: 300,
            auto_read_labels: Vec::new(),
            auto_reply_labels: Vec::new(),
            custom_instructions: String::new(),
            customer_notes: HashMap::new(),
            routes: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaRef {
    pub kind: String,
    pub url: String,
    pub thumb_url: String,
    pub title: String,
    pub size_bytes: i64,
    pub local_path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ZaloMessageEnvelope {
    pub schema_version: u32,
    pub channel: String,
    pub group_id: String,
    pub group_name: String,
    pub is_group: bool,
    pub routed_mode: RouteMode,
    pub owner_label: String,
    pub source_tag: String,
    pub sender_id: String,
    pub sender_name: String,
    pub is_mine: bool,
    pub message_id: String,
    pub cli_message_id: String,
    pub msg_type: String,
    pub text: String,
    pub media_urls: Vec<String>,
    pub media_refs: Vec<MediaRef>,
    pub quote: Option<Value>,
    pub timestamp_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MatchedPropertySummary {
    pub uuid: String,
    pub code: Option<String>,
    pub title: String,
    pub district: String,
    pub price_text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatSuggestion {
    pub thread_id: String,
    pub inquiry_id: String,
    pub intent: String,
    pub confidence: f32,
    pub routing_action: String,
    pub suggested_reply: String,
    pub privacy_passed: bool,
    pub matched_property: Option<MatchedPropertySummary>,
    pub received_ts_ms: i64,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecallEvent {
    pub thread_id: String,
    pub message_id: String,
    pub recalled_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadCatalogItem {
    pub group_id: String,
    pub group_name: String,
    pub is_group: bool,
    pub routed_mode: RouteMode,
    pub owner_label: String,
    pub source_tag: String,
    pub last_ts: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
}

#[derive(Debug, Default)]
struct ConfigCache {
    cfg: LuxPilotConfig,
    mtime: Option<SystemTime>,
}

#[derive(Debug, Default)]
struct DedupRing {
    order: VecDeque<String>,
    seen: HashSet<String>,
}

impl DedupRing {
    fn insert_if_new(&mut self, key: String) -> bool {
        if key.is_empty() || self.seen.contains(&key) {
            return false;
        }
        if self.order.len() >= DEDUP_CAP {
            if let Some(old) = self.order.pop_front() {
                self.seen.remove(&old);
            }
        }
        self.seen.insert(key.clone());
        self.order.push_back(key);
        true
    }
}

#[derive(Debug, Default)]
struct SendRateLimiter {
    last_send: Option<Instant>,
    recent: VecDeque<Instant>,
}

impl SendRateLimiter {
    fn check_and_record(&mut self, now: Instant) -> Result<(), u64> {
        if let Some(prev) = self.last_send {
            let elapsed = now.saturating_duration_since(prev);
            if elapsed < SEND_MIN_INTERVAL {
                let wait_ms = SEND_MIN_INTERVAL.saturating_sub(elapsed).as_millis() as u64;
                return Err(wait_ms.max(100));
            }
        }
        let window = Duration::from_secs(60);
        while self
            .recent
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= window)
        {
            self.recent.pop_front();
        }
        if self.recent.len() >= SEND_MAX_PER_MIN {
            let oldest = *self.recent.front().unwrap_or(&now);
            let wait_ms = window
                .saturating_sub(now.saturating_duration_since(oldest))
                .as_millis() as u64;
            return Err(wait_ms.max(500));
        }
        self.last_send = Some(now);
        self.recent.push_back(now);
        Ok(())
    }
}

#[derive(Clone)]
struct ResolvedRoute {
    mode: RouteMode,
    owner_label: String,
    source_tag: String,
    group_name: String,
}

#[derive(Clone)]
struct RuntimeState {
    cfg: Arc<RwLock<ConfigCache>>,
    ui_tx: zalo_app::EventTx,
    http: reqwest::Client,
    rate_limiter: Arc<Mutex<SendRateLimiter>>,
    recalls: Arc<Mutex<VecDeque<RecallEvent>>>,
}

static RUNTIME: OnceLock<RuntimeState> = OnceLock::new();
static WORKER_STARTED: OnceLock<()> = OnceLock::new();
static CONFIG_WRITE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn config_write_lock() -> &'static Mutex<()> {
    CONFIG_WRITE_LOCK.get_or_init(|| Mutex::new(()))
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn config_path() -> PathBuf {
    api::data_dir().join(CONFIG_FILENAME)
}

fn threads_catalog_path() -> PathBuf {
    api::data_dir().join(THREADS_CATALOG_FILENAME)
}

fn shared_cfg() -> &'static Arc<RwLock<ConfigCache>> {
    static FALLBACK_CFG: OnceLock<Arc<RwLock<ConfigCache>>> = OnceLock::new();
    if let Some(rt) = RUNTIME.get() {
        &rt.cfg
    } else {
        FALLBACK_CFG.get_or_init(|| Arc::new(RwLock::new(ConfigCache::default())))
    }
}

fn build_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

/// Validates that an outbound Real_estate URL strictly targets a loopback host (`127.0.0.1`, `::1`, `localhost`).
pub fn validate_loopback_base_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let rest = trimmed
        .strip_prefix("http://")
        .ok_or_else(|| "real_estate_base_url must use http:// on loopback".to_string())?;
    let authority = rest.split('/').next().unwrap_or("");
    let host = if let Some(after_open) = authority.strip_prefix('[') {
        let end = after_open
            .find(']')
            .ok_or_else(|| "invalid IPv6 bracket in real_estate_base_url".to_string())?;
        &after_open[..end]
    } else {
        authority.split(':').next().unwrap_or("")
    };
    if host.eq_ignore_ascii_case("localhost") {
        return Ok(trimmed.to_string());
    }
    let ip: IpAddr = host
        .parse()
        .map_err(|_| format!("non-loopback host rejected: {host}"))?;
    if !ip.is_loopback() {
        return Err(format!("non-loopback IP rejected: {host}"));
    }
    Ok(trimmed.to_string())
}

/// Validates that an inbound server bind address is strictly loopback (`127.0.0.1:<port>` or `[::1]:<port>`).
pub fn validate_loopback_bind(raw: &str) -> Result<SocketAddr, String> {
    let addr: SocketAddr = raw
        .trim()
        .parse()
        .map_err(|e| format!("invalid bind_addr '{raw}': {e}"))?;
    if !addr.ip().is_loopback() {
        return Err(format!("non-loopback bind_addr rejected: {}", addr.ip()));
    }
    Ok(addr)
}

fn is_loopback_origin(origin: &str) -> bool {
    let lower = origin.trim().to_ascii_lowercase();
    let Some(rest) = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))
    else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let host = if let Some(after_open) = authority.strip_prefix('[') {
        after_open
            .find(']')
            .map(|idx| &after_open[..idx])
            .unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    host == "localhost"
        || host
            .parse::<IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
}

fn label_names_for_thread(
    labels: &[api::ConvLabel],
    thread_id: &str,
    thread_label_ids: &[i64],
) -> Vec<String> {
    let tid = thread_id.trim();
    let tid_clean = tid
        .strip_prefix('g')
        .or_else(|| tid.strip_prefix('u'))
        .unwrap_or(tid);
    let mut out = Vec::new();
    for lb in labels {
        let name = lb.text.trim();
        if name.is_empty() {
            continue;
        }
        let id_hit = thread_label_ids.contains(&lb.id);
        let conv_hit = !tid.is_empty()
            && lb.conversations.iter().any(|c| {
                let ct = c.trim();
                let cc = ct
                    .strip_prefix('g')
                    .or_else(|| ct.strip_prefix('u'))
                    .unwrap_or(ct);
                ct == tid || cc == tid_clean
            });
        if id_hit || conv_hit {
            out.push(name.to_string());
        }
    }
    out
}

fn resolve_route(
    cfg: &LuxPilotConfig,
    thread_id: &str,
    thread_name: &str,
    is_group: bool,
) -> ResolvedRoute {
    resolve_route_with_labels(cfg, thread_id, thread_name, is_group, &[])
}

fn resolve_route_with_labels(
    cfg: &LuxPilotConfig,
    thread_id: &str,
    thread_name: &str,
    is_group: bool,
    thread_labels: &[String],
) -> ResolvedRoute {
    let tid = thread_id.trim();
    let tname_trim = thread_name.trim();
    let matched = cfg
        .routes
        .iter()
        .find(|r| !r.group_id.trim().is_empty() && r.group_id.trim() == tid)
        .or_else(|| {
            if tname_trim.is_empty() {
                None
            } else {
                cfg.routes.iter().find(|r| {
                    r.group_id.trim().is_empty()
                        && !r.group_name.trim().is_empty()
                        && r.group_name.trim().eq_ignore_ascii_case(tname_trim)
                })
            }
        });

    if let Some(route) = matched {
        let gname = if !tname_trim.is_empty() {
            tname_trim.to_string()
        } else {
            route.group_name.clone()
        };
        return ResolvedRoute {
            mode: route.mode,
            owner_label: route.owner_label.clone(),
            source_tag: route.source_tag.clone(),
            group_name: gname,
        };
    }

    if !cfg.auto_reply_labels.is_empty() && !thread_labels.is_empty() {
        for lbl in thread_labels {
            let lbl_norm = lbl.trim().to_lowercase();
            if lbl_norm.is_empty() {
                continue;
            }
            if cfg
                .auto_reply_labels
                .iter()
                .any(|al| al.trim().to_lowercase() == lbl_norm)
            {
                return ResolvedRoute {
                    mode: RouteMode::CustomerChat,
                    owner_label: String::new(),
                    source_tag: lbl.trim().to_string(),
                    group_name: tname_trim.to_string(),
                };
            }
        }
    }

    if !cfg.auto_read_labels.is_empty() && !thread_labels.is_empty() {
        for lbl in thread_labels {
            let lbl_norm = lbl.trim().to_lowercase();
            if lbl_norm.is_empty() {
                continue;
            }
            if cfg
                .auto_read_labels
                .iter()
                .any(|al| al.trim().to_lowercase() == lbl_norm)
            {
                return ResolvedRoute {
                    mode: RouteMode::IngestRoom,
                    owner_label: String::new(),
                    source_tag: lbl.trim().to_string(),
                    group_name: tname_trim.to_string(),
                };
            }
        }
    }

    let fallback_mode = if !is_group {
        cfg.default_1on1_mode.to_route_mode()
    } else {
        RouteMode::Ignore
    };
    ResolvedRoute {
        mode: fallback_mode,
        owner_label: String::new(),
        source_tag: if fallback_mode == RouteMode::CustomerChat {
            "zalo_direct_inquiry".to_string()
        } else {
            String::new()
        },
        group_name: tname_trim.to_string(),
    }
}

fn write_json_atomic<T: Serialize>(path: &Path, val: &T) -> Result<Option<SystemTime>, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let body = serde_json::to_string_pretty(val).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(std::fs::metadata(path).and_then(|m| m.modified()).ok())
}

fn load_or_init_config_at(path: &Path) -> LuxPilotConfig {
    if !path.exists() {
        let def = LuxPilotConfig::default();
        let _ = write_json_atomic(path, &def);
        return def;
    }
    match std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<LuxPilotConfig>(&s).ok())
    {
        Some(cfg) => cfg,
        None => LuxPilotConfig::default(),
    }
}

fn mutate_and_save_config_at(
    path: &Path,
    cache: &Arc<RwLock<ConfigCache>>,
    mutate: impl FnOnce(&mut LuxPilotConfig),
) -> Result<LuxPilotConfig, String> {
    let _guard = config_write_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut cfg = load_or_init_config_at(path);
    mutate(&mut cfg);
    let mtime = write_json_atomic(path, &cfg)?;
    if let Ok(mut g) = cache.write() {
        g.cfg = cfg.clone();
        g.mtime = mtime;
    }
    Ok(cfg)
}

fn apply_thread_route_mode(
    cfg: &mut LuxPilotConfig,
    thread_id: &str,
    thread_name: &str,
    mode: RouteMode,
) {
    let tid = thread_id.trim();
    if tid.is_empty() {
        return;
    }
    let tname = thread_name.trim();
    let existing_idx = cfg
        .routes
        .iter()
        .position(|r| !r.group_id.trim().is_empty() && r.group_id.trim() == tid)
        .or_else(|| {
            if tname.is_empty() {
                None
            } else {
                cfg.routes.iter().position(|r| {
                    r.group_id.trim().is_empty()
                        && !r.group_name.trim().is_empty()
                        && r.group_name.trim().eq_ignore_ascii_case(tname)
                })
            }
        });

    if let Some(route) = existing_idx.map(|i| &mut cfg.routes[i]) {
        route.group_id = tid.to_string();
        if !tname.is_empty() {
            route.group_name = tname.to_string();
        }
        route.mode = mode;
        if mode == RouteMode::IngestRoom && route.source_tag.trim().is_empty() {
            route.source_tag = "muse_export".to_string();
        }
    } else {
        // Persist explicit `ignore` entries too so toggling Off overrides `default_1on1_mode`.
        cfg.routes.push(GroupRoute {
            group_id: tid.to_string(),
            group_name: tname.to_string(),
            owner_label: String::new(),
            source_tag: if mode == RouteMode::IngestRoom {
                "muse_export".to_string()
            } else {
                String::new()
            },
            mode,
        });
    }

    if mode != RouteMode::Ignore {
        cfg.enabled = true;
    }
}

fn refresh_config_if_changed(path: &Path, cache: &Arc<RwLock<ConfigCache>>) {
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let needs_reload = {
        let Ok(g) = cache.read() else {
            return;
        };
        g.mtime.is_none() || mtime != g.mtime
    };
    if !needs_reload {
        return;
    }
    let _guard = config_write_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let cfg = load_or_init_config_at(path);
    let refreshed_mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if let Ok(mut g) = cache.write() {
        g.cfg = cfg;
        g.mtime = refreshed_mtime;
    }
}

fn current_config() -> LuxPilotConfig {
    shared_cfg()
        .read()
        .map(|g| g.cfg.clone())
        .unwrap_or_default()
}

/// Hooks `take_events()` in `src/api.rs` with zero impact on GPUI delivery latency.
pub fn tap_events(
    mut raw_rx: mpsc::UnboundedReceiver<(String, Value)>,
    ui_tx: zalo_app::EventTx,
) -> mpsc::UnboundedReceiver<(String, Value)> {
    let (ui_out_tx, ui_out_rx) = mpsc::unbounded_channel();
    let (bridge_tx, bridge_rx) = mpsc::channel::<Value>(BRIDGE_CHANNEL_CAP);

    ensure_worker_started(bridge_rx, ui_tx);

    drop(spawn_bg(async move {
        while let Some((ev, payload)) = raw_rx.recv().await {
            if ev == "chat-event"
                && matches!(
                    payload.get("type").and_then(|v| v.as_str()),
                    Some("message" | "recall")
                )
            {
                let _ = bridge_tx.try_send(payload.clone());
            }
            if ui_out_tx.send((ev, payload)).is_err() {
                break;
            }
        }
    }));

    ui_out_rx
}

fn ensure_worker_started(bridge_rx: mpsc::Receiver<Value>, ui_tx: zalo_app::EventTx) {
    let rt = RUNTIME.get_or_init(|| RuntimeState {
        cfg: Arc::new(RwLock::new(ConfigCache::default())),
        ui_tx: ui_tx.clone(),
        http: build_http_client(),
        rate_limiter: Arc::new(Mutex::new(SendRateLimiter::default())),
        recalls: Arc::new(Mutex::new(VecDeque::new())),
    });
    if WORKER_STARTED.set(()).is_ok() {
        let rt_clone = rt.clone();
        drop(spawn_bg(async move {
            run_worker(rt_clone, bridge_rx).await;
        }));
    }
}

struct ServerHandle {
    bind_addr: String,
    shutdown_tx: watch::Sender<bool>,
}

async fn sync_server_lifecycle(rt: &RuntimeState, cfg: &LuxPilotConfig, slot: &mut Option<ServerHandle>) {
    if !cfg.enabled {
        if let Some(h) = slot.take() {
            let _ = h.shutdown_tx.send(true);
        }
        return;
    }

    let Ok(addr) = validate_loopback_bind(&cfg.bind_addr) else {
        tracing::warn!("[luxpilot] invalid loopback bind_addr: {}", cfg.bind_addr);
        if let Some(h) = slot.take() {
            let _ = h.shutdown_tx.send(true);
        }
        return;
    };

    let desired = addr.to_string();
    if let Some(existing) = slot.as_ref() {
        if existing.bind_addr == desired {
            return;
        }
    }

    if let Some(prev) = slot.take() {
        let _ = prev.shutdown_tx.send(true);
    }

    let token = match tokio::task::spawn_blocking(zalo_app::vault::load_or_create_luxpilot_token).await {
        Ok(Ok(t)) => t,
        Ok(Err(e)) => {
            tracing::warn!("[luxpilot] could not load keyring token, local server disabled: {e}");
            return;
        }
        Err(e) => {
            tracing::warn!("[luxpilot] token task join failed: {e}");
            return;
        }
    };

    let Ok(listener) = TcpListener::bind(addr).await else {
        tracing::warn!("[luxpilot] failed to bind localhost server on {addr}");
        return;
    };

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let rt_srv = rt.clone();
    drop(spawn_bg(async move {
        tracing::info!("[luxpilot] local bridge server listening on http://{addr}");
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else {
                        break;
                    };
                    let rt_conn = rt_srv.clone();
                    let tok_conn = token.clone();
                    drop(spawn_bg(async move {
                        handle_http_conn(stream, rt_conn, tok_conn).await;
                    }));
                }
            }
        }
    }));

    *slot = Some(ServerHandle {
        bind_addr: desired,
        shutdown_tx,
    });
}

async fn run_worker(rt: RuntimeState, mut bridge_rx: mpsc::Receiver<Value>) {
    let cfg_path = config_path();
    let cfg_cache = rt.cfg.clone();
    let path_init = cfg_path.clone();
    let _ = tokio::task::spawn_blocking(move || refresh_config_if_changed(&path_init, &cfg_cache)).await;

    let mut server_handle: Option<ServerHandle> = None;
    let initial_cfg = current_config();
    sync_server_lifecycle(&rt, &initial_cfg, &mut server_handle).await;

    let mut dedup = DedupRing::default();
    let mut tick = tokio::time::interval(Duration::from_secs(3));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = tick.tick() => {
                let p = cfg_path.clone();
                let c = rt.cfg.clone();
                let _ = tokio::task::spawn_blocking(move || refresh_config_if_changed(&p, &c)).await;
                let latest = current_config();
                sync_server_lifecycle(&rt, &latest, &mut server_handle).await;
            }
            maybe_payload = bridge_rx.recv() => {
                let Some(payload) = maybe_payload else {
                    break;
                };
                let cfg = current_config();
                if !cfg.enabled {
                    continue;
                }
                if payload.get("type").and_then(|v| v.as_str()) == Some("recall") {
                    if let Ok(mut ring) = rt.recalls.lock() {
                        record_recall_event(&mut ring, &payload, now_epoch_ms());
                    }
                    continue;
                }
                handle_live_message(&rt, &cfg, &mut dedup, payload);
            }
        }
    }
}

fn handle_live_message(
    rt: &RuntimeState,
    cfg: &LuxPilotConfig,
    dedup: &mut DedupRing,
    payload: Value,
) {
    let tid = payload
        .get("thread_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if tid.is_empty() {
        return;
    }

    let msg = api::message_from_event(&payload);
    let msg_id = if !msg.id.trim().is_empty() {
        msg.id.trim().to_string()
    } else if !msg.cli_id.trim().is_empty() {
        format!("cli:{}", msg.cli_id.trim())
    } else {
        format!("ts:{}:{}", msg.ts, msg.sender_uid)
    };
    if !dedup.insert_if_new(format!("{tid}:{msg_id}")) {
        return;
    }

    let payload_is_group = payload.get("is_group").and_then(|v| v.as_bool());
    let rt_bg = rt.clone();
    let cfg_bg = cfg.clone();

    drop(spawn_bg(async move {
        let tid_db = tid.clone();
        let (is_group, thread_name) = tokio::task::spawn_blocking(move || {
            let grp = payload_is_group.unwrap_or_else(|| api::luxpilot_is_group(&tid_db));
            let name = api::thread_name_from_db(&tid_db).unwrap_or_default();
            (grp, name)
        })
        .await
        .unwrap_or((payload_is_group.unwrap_or(false), String::new()));

        let label_state = api::cached_labels();
        let thread_labels = label_names_for_thread(&label_state.labels, &tid, &[]);
        let route = resolve_route_with_labels(&cfg_bg, &tid, &thread_name, is_group, &thread_labels);
        match route.mode {
            RouteMode::Ignore => {}
            RouteMode::IngestRoom => {
                if msg.mine && !cfg_bg.ingest_include_self {
                    return;
                }
                if !is_within_age(msg.ts, cfg_bg.ingest_max_age_secs) {
                    return;
                }
                let Ok(base) = validate_loopback_base_url(&cfg_bg.real_estate_base_url) else {
                    return;
                };
                let envelope = message_to_envelope(&tid, is_group, &route, &msg);
                let url = format!("{base}/api/integrations/zalo/message");
                let _ = post_json::<ZaloMessageEnvelope, Value>(&rt_bg.http, &url, &envelope, 5).await;
            }
            RouteMode::CustomerChat => {
                if msg.mine || !is_within_age(msg.ts, cfg_bg.suggest_max_age_secs) {
                    return;
                }
                let trimmed_text = msg.text.trim();
                if trimmed_text.is_empty() {
                    return;
                }
                let _ = fetch_and_emit_suggestion(
                    &rt_bg.http,
                    &rt_bg.ui_tx,
                    &cfg_bg,
                    &tid,
                    &msg.sender_uid,
                    &msg.sender,
                    trimmed_text,
                    None,
                )
                .await;
            }
        }
    }));
}

fn is_within_age(ts_ms: i64, max_age_secs: u64) -> bool {
    if max_age_secs == 0 || ts_ms <= 0 {
        return true;
    }
    let now = now_epoch_ms();
    if now <= ts_ms {
        return true;
    }
    ((now - ts_ms) as u64) <= max_age_secs.saturating_mul(1000)
}

fn message_to_envelope(
    tid: &str,
    is_group: bool,
    route: &ResolvedRoute,
    msg: &Message,
) -> ZaloMessageEnvelope {
    let mut media_urls = Vec::new();
    let mut media_refs = Vec::new();
    if let Some(att) = &msg.attachment {
        let primary = if !att.href.trim().is_empty() {
            att.href.trim().to_string()
        } else if !att.url.trim().is_empty() {
            att.url.trim().to_string()
        } else {
            String::new()
        };
        if !primary.is_empty() {
            media_urls.push(primary.clone());
        }
        if !primary.is_empty() || !att.thumb.trim().is_empty() {
            media_refs.push(MediaRef {
                kind: att.kind.clone(),
                url: primary,
                thumb_url: att.thumb.clone(),
                title: att.title.clone(),
                size_bytes: att.size,
                local_path: None,
            });
        }
    }
    let quote = msg.quote.as_ref().map(|q| {
        json!({
            "owner": q.owner,
            "owner_id": q.owner_id,
            "msg": q.msg,
            "msg_id": q.msg_id,
            "ts": q.ts,
        })
    });
    ZaloMessageEnvelope {
        schema_version: 1,
        channel: "zalo".to_string(),
        group_id: tid.to_string(),
        group_name: route.group_name.clone(),
        is_group,
        routed_mode: route.mode,
        owner_label: route.owner_label.clone(),
        source_tag: route.source_tag.clone(),
        sender_id: msg.sender_uid.clone(),
        sender_name: msg.sender.clone(),
        is_mine: msg.mine,
        message_id: msg.id.clone(),
        cli_message_id: msg.cli_id.clone(),
        msg_type: msg.kind.clone(),
        text: msg.text.clone(),
        media_urls,
        media_refs,
        quote,
        timestamp_ms: msg.ts,
    }
}

async fn post_json<Req: Serialize, Resp: for<'de> Deserialize<'de>>(
    client: &reqwest::Client,
    url: &str,
    payload: &Req,
    timeout_secs: u64,
) -> Result<Resp, String> {
    let body = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
    let resp = client
        .post(url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .timeout(Duration::from_secs(timeout_secs))
        .body(body)
        .send()
        .await
        .map_err(|e| format!("HTTP request failed: {e}"))?;
    let status = resp.status();
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        let preview = String::from_utf8_lossy(&bytes);
        return Err(format!("HTTP {}: {}", status.as_u16(), preview.chars().take(160).collect::<String>()));
    }
    serde_json::from_slice::<Resp>(&bytes).map_err(|e| format!("invalid JSON response: {e}"))
}

fn record_recall_event(ring: &mut VecDeque<RecallEvent>, payload: &Value, now_ms: i64) {
    let tid = payload
        .get("thread_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if tid.is_empty() {
        return;
    }
    let Some(ids) = payload.get("ids").and_then(|v| v.as_array()) else {
        return;
    };
    for id_val in ids {
        let mid = match id_val {
            Value::String(s) => s.trim().to_string(),
            Value::Number(n) => n.to_string(),
            _ => continue,
        };
        if mid.is_empty() {
            continue;
        }
        if ring.iter().any(|e| e.thread_id == tid && e.message_id == mid) {
            continue;
        }
        if ring.len() >= MAX_RECALL_EVENTS {
            ring.pop_front();
        }
        ring.push_back(RecallEvent {
            thread_id: tid.to_string(),
            message_id: mid,
            recalled_at_ms: now_ms,
        });
    }
}

fn build_suggest_request_body(
    cfg: &LuxPilotConfig,
    tid: &str,
    sender_id: &str,
    sender_name: &str,
    message_text: &str,
    conv_lines: Vec<String>,
    steering_prompt: Option<&str>,
) -> Value {
    let mut req_body = json!({
        "channel": "zalo",
        "sender_id": if sender_id.trim().is_empty() { tid } else { sender_id },
        "sender_name": if sender_name.trim().is_empty() { Value::Null } else { Value::String(sender_name.to_string()) },
        "message_text": message_text,
        "conversation_history": conv_lines,
        "language": cfg.reply_language.code(message_text),
    });
    if let Some(obj) = req_body.as_object_mut() {
        let inst = cfg.custom_instructions.trim();
        if !inst.is_empty() {
            obj.insert("custom_instructions".to_string(), Value::String(inst.to_string()));
        }
        if let Some(note) = cfg.customer_notes.get(tid).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            obj.insert("customer_note".to_string(), Value::String(note.to_string()));
        }
        if let Some(steer) = steering_prompt.map(str::trim).filter(|s| !s.is_empty()) {
            obj.insert("steering_prompt".to_string(), Value::String(steer.to_string()));
        }
    }
    req_body
}

async fn fetch_and_emit_suggestion(
    http: &reqwest::Client,
    ui_tx: &zalo_app::EventTx,
    cfg: &LuxPilotConfig,
    tid: &str,
    sender_id: &str,
    sender_name: &str,
    message_text: &str,
    steering_prompt: Option<&str>,
) -> Result<(), String> {
    let base = validate_loopback_base_url(&cfg.real_estate_base_url)?;
    let tid_hist = tid.to_string();
    let history = tokio::task::spawn_blocking(move || {
        api::luxpilot_history_local(&tid_hist, None, None, 8).unwrap_or_default()
    })
    .await
    .unwrap_or_default();

    let conv_lines: Vec<String> = history
        .iter()
        .rev()
        .filter(|m| !m.text.trim().is_empty())
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|m| {
            let role = if m.mine { "Môi giới" } else { "Khách" };
            format!("{role}: {}", m.text.trim())
        })
        .collect();

    let req_body = build_suggest_request_body(
        cfg,
        tid,
        sender_id,
        sender_name,
        message_text,
        conv_lines,
        steering_prompt,
    );

    let url = format!("{base}/api/inquiries/suggest");
    let suggestion = match post_json::<Value, Value>(http, &url, &req_body, 12).await {
        Ok(v) => {
            let matched = v.get("matched_property").and_then(|p| {
                if p.is_null() {
                    return None;
                }
                Some(MatchedPropertySummary {
                    uuid: p.get("uuid").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    code: p.get("code").and_then(|x| x.as_str()).map(str::to_string),
                    title: p.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    district: p.get("district").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    price_text: p.get("price_text").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                })
            });
            ChatSuggestion {
                thread_id: tid.to_string(),
                inquiry_id: v.get("inquiry_id").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                intent: v.get("intent").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                confidence: v.get("confidence").and_then(|x| x.as_f64()).unwrap_or(0.0) as f32,
                routing_action: v.get("routing_action").and_then(|x| x.as_str()).unwrap_or("suggest_only").to_string(),
                suggested_reply: v.get("suggested_reply").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                privacy_passed: v.get("privacy_passed").and_then(|x| x.as_bool()).unwrap_or(false),
                matched_property: matched,
                received_ts_ms: now_epoch_ms(),
                error: None,
            }
        }
        Err(err) => ChatSuggestion {
            thread_id: tid.to_string(),
            received_ts_ms: now_epoch_ms(),
            error: Some(err),
            ..Default::default()
        },
    };

    let _ = ui_tx.send((
        "luxpilot-suggest".to_string(),
        serde_json::to_value(&suggestion).unwrap_or(Value::Null),
    ));
    Ok(())
}

/// Refreshes the read-only `luxpilot.threads.json` catalog on Tokio whenever `luxpilot.json` exists.
pub fn sync_threads_catalog(threads: &[Thread]) {
    let cfg = current_config();
    let path = threads_catalog_path();
    let label_state = api::cached_labels();
    let items: Vec<ThreadCatalogItem> = threads
        .iter()
        .filter(|th| !th.id.trim().is_empty() && !th.cloud)
        .map(|th| {
            let labels = label_names_for_thread(&label_state.labels, &th.id, &th.label_ids);
            let route = resolve_route_with_labels(&cfg, &th.id, &th.name, th.group, &labels);
            ThreadCatalogItem {
                group_id: th.id.clone(),
                group_name: th.name.clone(),
                is_group: th.group,
                routed_mode: route.mode,
                owner_label: route.owner_label,
                source_tag: route.source_tag,
                last_ts: th.last_ts,
                labels,
            }
        })
        .collect();
    drop(spawn_bg(async move {
        let _ = tokio::task::spawn_blocking(move || {
            if config_path().exists() {
                let _ = write_json_atomic(&path, &items);
            }
        })
        .await;
    }));
}

/// Fires `POST /api/inquiries/feedback` in background after a broker edits & sends a suggested reply.
pub fn spawn_feedback(inquiry_id: String, ai_suggested: String, user_final: String) {
    if inquiry_id.trim().is_empty() || user_final.trim().is_empty() {
        return;
    }
    let cfg = current_config();
    if !cfg.enabled {
        return;
    }
    let Ok(base) = validate_loopback_base_url(&cfg.real_estate_base_url) else {
        return;
    };
    let client = RUNTIME
        .get()
        .map(|r| r.http.clone())
        .unwrap_or_else(build_http_client);
    let url = format!("{base}/api/inquiries/feedback");
    let body = json!({
        "inquiry_id": inquiry_id,
        "ai_suggested": ai_suggested,
        "user_final": user_final,
    });
    drop(spawn_bg(async move {
        let _ = post_json::<Value, Value>(&client, &url, &body, 8).await;
    }));
}

/// Returns `true` when LuxPilot is enabled and the active thread resolves to `customer_chat`.
pub fn is_customer_chat_active(store: &Entity<AppStore>, cx: &App) -> bool {
    let cfg = current_config();
    if !cfg.enabled {
        return false;
    }
    let s = store.read(cx);
    let Some(th) = s.active_thread() else {
        return false;
    };
    if th.cloud || th.oa {
        return false;
    }
    let labels = label_names_for_thread(&s.conv_labels, &th.id, &th.label_ids);
    resolve_route_with_labels(&cfg, &th.id, &th.name, th.group, &labels).mode
        == RouteMode::CustomerChat
}

/// Returns `(thread_id, saved_note)` for the active `customer_chat` thread.
pub fn active_customer_note(store: &Entity<AppStore>, cx: &App) -> Option<(String, String)> {
    if !is_customer_chat_active(store, cx) {
        return None;
    }
    let cfg = current_config();
    let s = store.read(cx);
    let th = s.active_thread()?;
    let note = cfg.customer_notes.get(&th.id).cloned().unwrap_or_default();
    Some((th.id.clone(), note))
}

/// Inserts, updates, or removes (when blank) a per-thread customer note on `cfg`.
pub fn set_customer_note(cfg: &mut LuxPilotConfig, tid: &str, note: &str) {
    let tid = tid.trim();
    if tid.is_empty() {
        return;
    }
    let trimmed = note.trim();
    if trimmed.is_empty() {
        cfg.customer_notes.remove(tid);
    } else {
        cfg.customer_notes.insert(tid.to_string(), trimmed.to_string());
    }
}

/// Persists a per-thread customer note off the UI thread and notifies observers.
pub fn save_customer_note_async(
    store: Entity<AppStore>,
    tid: String,
    note: String,
    cx: &mut App,
) {
    let tid = tid.trim().to_string();
    if tid.is_empty() {
        return;
    }
    let Some(rt) = RUNTIME.get() else {
        return;
    };
    let cfg_cache = rt.cfg.clone();
    let sess_gen = store.read(cx).session_gen;
    cx.spawn(async move |cx: &mut gpui::AsyncApp| {
        let tid_w = tid.clone();
        let note_w = note.clone();
        let saved = spawn_bg(async move {
            tokio::task::spawn_blocking(move || {
                mutate_and_save_config_at(&config_path(), &cfg_cache, move |cfg| {
                    set_customer_note(cfg, &tid_w, &note_w);
                })
            })
            .await
        })
        .await;
        if matches!(saved, Ok(Ok(_))) {
            let _ = store.update(cx, |s, cx| {
                if s.session_gen == sess_gen {
                    cx.notify();
                }
            });
        }
    })
    .detach();
}

/// Triggers an on-demand `POST /api/inquiries/suggest` for the active `customer_chat` thread.
pub fn request_manual_suggest(
    store: Entity<AppStore>,
    steering_prompt: Option<String>,
    cx: &mut App,
) {
    let cfg = current_config();
    if !cfg.enabled {
        return;
    }
    let (tid, sender_name, last_msg, sess_gen) = {
        let s = store.read(cx);
        let Some(th) = s.active_thread() else {
            return;
        };
        let last_customer = s
            .messages
            .iter()
            .rev()
            .find(|m| !m.mine && !m.text.trim().is_empty())
            .or_else(|| s.messages.iter().rev().find(|m| !m.text.trim().is_empty()))
            .map(|m| (m.sender_uid.clone(), m.sender.clone(), m.text.clone()));
        let Some((suid, sname, msg_text)) = last_customer else {
            return;
        };
        (
            th.id.clone(),
            if sname.trim().is_empty() { th.name.clone() } else { sname },
            (suid, msg_text),
            s.session_gen,
        )
    };

    store.update(cx, |s, cx| {
        s.luxpilot_busy_tid = Some(tid.clone());
        cx.notify();
    });

    let http = RUNTIME
        .get()
        .map(|r| r.http.clone())
        .unwrap_or_else(build_http_client);
    let ui_tx = api::events_tx();
    let store_done = store.clone();
    let tid_done = tid.clone();
    drop(spawn_bg(async move {
        let _ = fetch_and_emit_suggestion(
            &http,
            &ui_tx,
            &cfg,
            &tid,
            &last_msg.0,
            &sender_name,
            &last_msg.1,
            steering_prompt.as_deref(),
        )
        .await;
    }));
    cx.spawn(async move |cx: &mut gpui::AsyncApp| {
        cx.background_executor().timer(Duration::from_secs(13)).await;
        store_done.update(cx, |s, cx| {
            if s.session_gen == sess_gen && s.luxpilot_busy_tid.as_deref() == Some(tid_done.as_str()) {
                s.luxpilot_busy_tid = None;
                cx.notify();
            }
        });
    })
    .detach();
}

/// Handles `luxpilot-suggest` and `luxpilot-sent` events on the GPUI UI thread.
pub fn handle_ui_event(store: &Entity<AppStore>, ev: &str, payload: Value, cx: &mut App) {
    match ev {
        "luxpilot-suggest" => {
            let Ok(sug) = serde_json::from_value::<ChatSuggestion>(payload) else {
                return;
            };
            if sug.thread_id.is_empty() {
                return;
            }
            store.update(cx, |s, cx| {
                if !s.logged_in {
                    return;
                }
                if s.luxpilot_busy_tid.as_deref() == Some(sug.thread_id.as_str()) {
                    s.luxpilot_busy_tid = None;
                }
                if let Some(err) = sug.error.as_ref() {
                    if s.active.as_deref() == Some(sug.thread_id.as_str()) {
                        let msg = format!(
                            "{}: {err}",
                            t(s.lang(), "LuxPilot không kết nối được Real_estate", "LuxPilot could not reach Real_estate")
                        );
                        s.show_toast(msg, true, cx);
                    }
                    cx.notify();
                    return;
                }
                if !sug.suggested_reply.trim().is_empty() {
                    s.luxpilot_suggestions.insert(sug.thread_id.clone(), sug);
                }
                cx.notify();
            });
        }
        "luxpilot-sent" => {
            let tid = payload
                .get("thread_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if tid.is_empty() {
                return;
            }
            let is_active = store.update(cx, |s, cx| {
                s.luxpilot_suggestions.remove(&tid);
                s.luxpilot_feedback.remove(&tid);
                let active = s.logged_in && s.active.as_deref() == Some(tid.as_str());
                cx.notify();
                active
            });
            if is_active {
                chat_actions::reload_chat(store.clone(), tid, cx);
            }
        }
        _ => {}
    }
}

/// Returns the active conversation's effective LuxPilot permission mode, or `None` for Cloud/OA/no thread.
pub fn active_thread_route_mode(store: &Entity<AppStore>, cx: &App) -> Option<RouteMode> {
    let s = store.read(cx);
    let th = s.active_thread()?;
    if th.cloud || th.oa {
        return None;
    }
    let cfg = current_config();
    if !cfg.enabled {
        return Some(RouteMode::Ignore);
    }
    let labels = label_names_for_thread(&s.conv_labels, &th.id, &th.label_ids);
    Some(resolve_route_with_labels(&cfg, &th.id, &th.name, th.group, &labels).mode)
}

/// Cycles the active conversation's permission (`Off -> Read -> Reply -> Off`) off the UI thread.
pub fn cycle_active_thread_permission(store: Entity<AppStore>, cx: &mut App) {
    let (tid, tname, is_group, thread_labels, sess_gen) = {
        let s = store.read(cx);
        let Some(th) = s.active_thread() else {
            return;
        };
        if th.cloud || th.oa {
            return;
        }
        let labels = label_names_for_thread(&s.conv_labels, &th.id, &th.label_ids);
        (th.id.clone(), th.name.clone(), th.group, labels, s.session_gen)
    };

    let cfg = current_config();
    let current = if cfg.enabled {
        resolve_route_with_labels(&cfg, &tid, &tname, is_group, &thread_labels).mode
    } else {
        RouteMode::Ignore
    };
    let next = current.next_permission();
    let cfg_cache = shared_cfg().clone();
    let path = config_path();
    let tid_save = tid.clone();
    let tname_save = tname.clone();
    let (tx, rx) = tokio::sync::oneshot::channel::<Result<(), String>>();

    drop(spawn_bg(async move {
        let res = tokio::task::spawn_blocking(move || {
            mutate_and_save_config_at(&path, &cfg_cache, |c| {
                apply_thread_route_mode(c, &tid_save, &tname_save, next);
            })
            .map(|_| ())
        })
        .await;
        let out = match res {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(e),
            Err(e) => Err(e.to_string()),
        };
        let _ = tx.send(out);
    }));

    cx.spawn(async move |cx: &mut gpui::AsyncApp| {
        let Ok(res) = rx.await else {
            return;
        };
        if let Err(err) = res {
            tracing::warn!("[luxpilot] failed to update thread permission: {err}");
            return;
        }
        let threads = store.update(cx, |s, cx| {
            if s.session_gen != sess_gen {
                return None;
            }
            if next != RouteMode::CustomerChat {
                s.luxpilot_suggestions.remove(&tid);
                s.luxpilot_feedback.remove(&tid);
                if s.luxpilot_busy_tid.as_deref() == Some(tid.as_str()) {
                    s.luxpilot_busy_tid = None;
                }
            }
            cx.notify();
            Some(s.threads.clone())
        });
        if let Some(threads) = threads {
            sync_threads_catalog(&threads);
        }
    })
    .detach();
}

/// Renders the compact 3-state permission toggle (`AI: Off` / `AI: Read` / `AI: Reply`) in `ComposerView`.
pub fn render_permission_toggle(
    store: Entity<AppStore>,
    mode: RouteMode,
    lang: Lang,
    pal: Palette,
) -> AnyElement {
    let (icon_kind, label, tip, bg, border, fg) = match mode {
        RouteMode::Ignore => (
            IconKind::EyeOff,
            t(lang, "AI: Tắt", "AI: Off"),
            t(
                lang,
                "AI chưa được phép đọc hội thoại này. Bấm để chuyển sang chế độ Đọc (Muse/bridge).",
                "AI cannot access this chat. Click to switch to Read mode (Muse/bridge).",
            ),
            pal.surface2,
            pal.border,
            pal.text2,
        ),
        RouteMode::IngestRoom => (
            IconKind::Eye,
            t(lang, "AI: Đọc", "AI: Read"),
            t(
                lang,
                "Chỉ đọc cho Muse/bridge (không tự gợi ý trả lời). Bấm để bật Gợi ý trả lời.",
                "Read-only for Muse/bridge (no auto-suggest). Click to enable Reply mode.",
            ),
            hexa(0x10b981, 0.14),
            hexa(0x10b981, 0.35),
            pal.green,
        ),
        RouteMode::CustomerChat => (
            IconKind::Sparkles,
            t(lang, "AI: Gợi ý", "AI: Reply"),
            t(
                lang,
                "Cho phép AI đọc và gợi ý trả lời cho hội thoại này. Bấm để tắt quyền AI.",
                "AI can read and suggest replies for this chat. Click to revoke AI access.",
            ),
            pal.accent_soft,
            pal.accent_border,
            pal.accent_fg,
        ),
    };

    div()
        .id("luxpilot-perm-toggle")
        .h(px(26.0))
        .px(px(8.0))
        .ml(px(4.0))
        .rounded(px(7.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .gap(px(4.0))
        .cursor_pointer()
        .hover(move |s| s.border_color(pal.border_strong))
        .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            cycle_active_thread_permission(store.clone(), cx);
        })
        .child(icon(icon_kind, 13.0, fg))
        .child(
            div()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .whitespace_nowrap()
                .child(label),
        )
        .into_any_element()
}

fn label_auto_mode(cfg: &LuxPilotConfig, label_name: &str) -> RouteMode {
    let norm = label_name.trim().to_lowercase();
    if norm.is_empty() {
        return RouteMode::Ignore;
    }
    if cfg
        .auto_reply_labels
        .iter()
        .any(|al| al.trim().to_lowercase() == norm)
    {
        RouteMode::CustomerChat
    } else if cfg
        .auto_read_labels
        .iter()
        .any(|al| al.trim().to_lowercase() == norm)
    {
        RouteMode::IngestRoom
    } else {
        RouteMode::Ignore
    }
}

fn cycle_auto_label_mode(cfg: &mut LuxPilotConfig, label_name: &str) -> RouteMode {
    let trimmed = label_name.trim();
    let norm = trimmed.to_lowercase();
    if norm.is_empty() {
        return RouteMode::Ignore;
    }
    let next = label_auto_mode(cfg, trimmed).next_permission();
    cfg.auto_read_labels
        .retain(|al| al.trim().to_lowercase() != norm);
    cfg.auto_reply_labels
        .retain(|al| al.trim().to_lowercase() != norm);
    match next {
        RouteMode::IngestRoom => {
            cfg.auto_read_labels.push(trimmed.to_string());
            cfg.enabled = true;
        }
        RouteMode::CustomerChat => {
            cfg.auto_reply_labels.push(trimmed.to_string());
            cfg.enabled = true;
        }
        RouteMode::Ignore => {}
    }
    next
}

/// Cycles a label's auto-mode (`Off -> Read -> Reply -> Off`) off the UI thread and refreshes UI + catalog.
pub fn toggle_label_auto_read_async(store: Entity<AppStore>, label_name: String, cx: &mut App) {
    let trimmed = label_name.trim().to_string();
    if trimmed.is_empty() {
        return;
    }
    let sess_gen = store.read(cx).session_gen;
    let cfg_cache = shared_cfg().clone();
    let path = config_path();
    let (tx, rx) = tokio::sync::oneshot::channel::<Result<RouteMode, String>>();

    drop(spawn_bg(async move {
        let res = tokio::task::spawn_blocking(move || {
            let mut next = RouteMode::Ignore;
            mutate_and_save_config_at(&path, &cfg_cache, |c| {
                next = cycle_auto_label_mode(c, &trimmed);
            })
            .map(|_| next)
        })
        .await;
        let out = match res {
            Ok(Ok(next)) => Ok(next),
            Ok(Err(e)) => Err(e),
            Err(e) => Err(e.to_string()),
        };
        let _ = tx.send(out);
    }));

    cx.spawn(async move |cx: &mut gpui::AsyncApp| {
        let Ok(res) = rx.await else {
            return;
        };
        if let Err(err) = res {
            tracing::warn!("[luxpilot] failed to cycle label AI mode: {err}");
            return;
        }
        let threads = store.update(cx, |s, cx| {
            if s.session_gen != sess_gen {
                return None;
            }
            cx.notify();
            Some(s.threads.clone())
        });
        if let Some(threads) = threads {
            sync_threads_catalog(&threads);
        }
    })
    .detach();
}

/// Renders a compact 3-state `AI: Off` / `AI: Read` / `AI: Reply` pill inside `LabelManagerModal` rows.
pub fn render_label_auto_read_toggle(
    store: Entity<AppStore>,
    label_id: i64,
    label_name: String,
    lang: Lang,
    pal: Palette,
) -> AnyElement {
    let cfg = current_config();
    let mode = label_auto_mode(&cfg, &label_name);
    let (icon_kind, label, tip, bg, border, fg) = match mode {
        RouteMode::IngestRoom => (
            IconKind::Eye,
            t(lang, "AI: Đọc", "AI: Read"),
            t(
                lang,
                "Tự động bật Đọc (AI: Read) cho hội thoại mang thẻ này. Bấm để chuyển sang AI: Gợi ý.",
                "Auto-enables Read mode for chats with this label. Click to switch to AI: Reply.",
            ),
            hexa(0x10b981, 0.14),
            hexa(0x10b981, 0.35),
            pal.green,
        ),
        RouteMode::CustomerChat => (
            IconKind::Sparkles,
            t(lang, "AI: Gợi ý", "AI: Reply"),
            t(
                lang,
                "Tự động bật Gợi ý trả lời (AI: Reply) cho hội thoại mang thẻ này (không tự gửi). Bấm để tắt.",
                "Auto-enables Reply suggestions for chats with this label (never auto-sends). Click to turn off.",
            ),
            pal.accent_soft,
            pal.accent_border,
            pal.accent_fg,
        ),
        RouteMode::Ignore => (
            IconKind::EyeOff,
            t(lang, "AI: Tắt", "AI: Off"),
            t(
                lang,
                "Bấm để bật chế độ Đọc (AI: Read) hoặc Gợi ý trả lời (AI: Reply) theo thẻ này.",
                "Click to cycle AI: Read / AI: Reply for all chats with this label.",
            ),
            pal.surface2,
            pal.border,
            pal.text2,
        ),
    };

    div()
        .id(SharedString::from(format!("luxpilot-lbl-toggle-{label_id}")))
        .h(px(24.0))
        .px(px(7.0))
        .rounded(px(6.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0()
        .cursor_pointer()
        .hover(move |s| s.border_color(pal.border_strong))
        .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            toggle_label_auto_read_async(store.clone(), label_name.clone(), cx);
        })
        .child(icon(icon_kind, 12.0, fg))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .whitespace_nowrap()
                .child(label),
        )
        .into_any_element()
}

/// Renders the compact `AI Gợi ý` pill inside `ComposerView::render_action_row`.
pub fn render_ai_pill(
    store: Entity<AppStore>,
    steer_input: Entity<InputState>,
    busy: bool,
    lang: Lang,
    pal: Palette,
) -> AnyElement {
    let label = if busy {
        t(lang, "Đang gợi ý…", "Suggesting…")
    } else {
        t(lang, "AI Gợi ý", "AI Suggest")
    };
    div()
        .id("luxpilot-ai-pill")
        .h(px(26.0))
        .px(px(8.0))
        .ml(px(4.0))
        .rounded(px(7.0))
        .bg(pal.accent_soft)
        .border_1()
        .border_color(pal.accent_border)
        .flex()
        .items_center()
        .gap(px(4.0))
        .cursor_pointer()
        .hover(move |s| s.bg(hexa(pal.accent_rgb, 0.24)))
        .tooltip(move |window, cx| {
            Tooltip::new(t(
                lang,
                "Hỏi LuxPilot gợi ý câu trả lời từ Real_estate",
                "Ask LuxPilot for a reply suggestion from Real_estate",
            ))
            .build(window, cx)
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            if !busy {
                let raw = steer_input.read(cx).value().to_string();
                let trimmed = raw.trim().to_string();
                let steer_opt = (!trimmed.is_empty()).then_some(trimmed);
                if !raw.is_empty() {
                    steer_input.update(cx, |inp, cx| inp.set_value("", window, cx));
                }
                request_manual_suggest(store.clone(), steer_opt, cx);
            }
        })
        .child(icon(IconKind::Sparkles, 13.0, pal.accent_fg))
        .child(
            div()
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.accent_fg)
                .whitespace_nowrap()
                .child(label),
        )
        .into_any_element()
}

/// Renders the compact `Ghi chú` / `Note` toggle pill next to `AI Suggest`.
pub fn render_note_toggle(
    has_note: bool,
    open: bool,
    lang: Lang,
    pal: Palette,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let (bg, border, fg) = if open || has_note {
        (pal.accent_soft, pal.accent_border, pal.accent_fg)
    } else {
        (pal.surface2, pal.border, pal.text2)
    };
    div()
        .id("luxpilot-note-toggle")
        .h(px(26.0))
        .px(px(7.0))
        .ml(px(4.0))
        .rounded(px(7.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .gap(px(4.0))
        .cursor_pointer()
        .hover(move |s| s.bg(hexa(pal.accent_rgb, 0.16)))
        .tooltip(move |window, cx| {
            Tooltip::new(t(
                lang,
                "Ghi chú cố định về khách (ngân sách, quận, lịch xem…) để AI không hỏi lại",
                "Saved customer note (budget, area, viewing…) so AI won't re-ask",
            ))
            .build(window, cx)
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_toggle(window, cx);
        })
        .when(has_note, |el| {
            el.child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(pal.accent_fg))
        })
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .whitespace_nowrap()
                .child(t(lang, "Ghi chú", "Note")),
        )
        .into_any_element()
}

/// Renders a compact manual `Upload Muse` button (Windows only).
pub fn render_upload_muse_button(lang: Lang, pal: Palette) -> Option<AnyElement> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (lang, pal);
        None
    }
    #[cfg(target_os = "windows")]
    {
        Some(
            div()
                .id("luxpilot-upload-muse")
                .h(px(26.0))
                .px(px(7.0))
                .ml(px(4.0))
                .rounded(px(7.0))
                .bg(pal.surface2)
                .border_1()
                .border_color(pal.border)
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(move |s| s.bg(hexa(pal.accent_rgb, 0.16)))
                .tooltip(move |window, cx| {
                    Tooltip::new(t(
                        lang,
                        "Xuất tin nhắn & upload lên Google Drive (Muse) ngay",
                        "Export messages & upload to Google Drive (Muse) now",
                    ))
                    .build(window, cx)
                })
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = std::thread::spawn(|| {
                        let script = r"D:\zalux-r-windows-x64\sync_muse_drive.ps1";
                        if std::path::Path::new(script).exists() {
                            let _ = std::process::Command::new("powershell.exe")
                                .args([
                                    "-NoProfile",
                                    "-ExecutionPolicy",
                                    "Bypass",
                                    "-File",
                                    script,
                                    "-Manual",
                                ])
                                .spawn();
                        }
                    });
                })
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text2)
                        .whitespace_nowrap()
                        .child(t(lang, "Muse", "Muse")),
                )
                .into_any_element(),
        )
    }
}
pub fn render_note_bar(
    store: Entity<AppStore>,
    tid: String,
    note_input: Entity<InputState>,
    lang: Lang,
    pal: Palette,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let st_save = store.clone();
    let tid_save = tid.clone();
    let inp_save = note_input.clone();
    let on_close = std::rc::Rc::new(on_close);
    let on_close_save = on_close.clone();

    let st_clear = store;
    let tid_clear = tid;
    let inp_clear = note_input.clone();

    div()
        .id("luxpilot-note-bar")
        .mx(px(12.0))
        .mb(px(6.0))
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(8.0))
        .bg(pal.surface2)
        .border_1()
        .border_color(pal.border)
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text2)
                .whitespace_nowrap()
                .child(t(lang, "Ghi chú khách:", "Customer note:")),
        )
        .child(div().flex_1().min_w(px(0.0)).child(Input::new(&note_input)))
        .child(
            div()
                .id("luxpilot-note-save")
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(pal.accent)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.accent_ink)
                .cursor_pointer()
                .hover(move |s| s.bg(pal.accent2))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    let note = inp_save.read(cx).value().to_string();
                    save_customer_note_async(st_save.clone(), tid_save.clone(), note, cx);
                    on_close_save(window, cx);
                })
                .child(t(lang, "Lưu", "Save")),
        )
        .child(
            div()
                .id("luxpilot-note-clear")
                .px(px(7.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(pal.surface)
                .border_1()
                .border_color(pal.border)
                .text_size(px(11.0))
                .text_color(pal.text2)
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    inp_clear.update(cx, |inp, cx| inp.set_value("", window, cx));
                    save_customer_note_async(st_clear.clone(), tid_clear.clone(), String::new(), cx);
                })
                .child(t(lang, "Xoá", "Clear")),
        )
        .child(
            div()
                .id("luxpilot-note-close")
                .px(px(6.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .text_size(px(12.0))
                .text_color(pal.text2)
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_close(window, cx);
                })
                .child("×"),
        )
        .into_any_element()
}

/// Renders the 1-click reply suggestion card above `ComposerView` when available.
pub fn render_suggestion_bar(
    store: Entity<AppStore>,
    sug: &ChatSuggestion,
    lang: Lang,
    pal: Palette,
) -> AnyElement {
    let tid = sug.thread_id.clone();
    let reply_text = sug.suggested_reply.clone();
    let inquiry_id = sug.inquiry_id.clone();
    let privacy_ok = sug.privacy_passed;

    let prop_chip = sug.matched_property.as_ref().map(|p| {
        let code = p.code.as_deref().unwrap_or("").trim();
        let prefix = if code.is_empty() { String::new() } else { format!("#{code} · ") };
        let price = if p.price_text.trim().is_empty() { String::new() } else { format!(" · {}", p.price_text.trim()) };
        format!("{prefix}{}{price}", p.title.trim())
    });

    let st_insert = store.clone();
    let tid_insert = tid.clone();
    let text_insert = reply_text.clone();
    let inq_insert = inquiry_id.clone();

    let st_send = store.clone();
    let tid_send = tid.clone();
    let text_send = reply_text.clone();
    let inq_send = inquiry_id.clone();

    let st_copy = store.clone();
    let text_copy = reply_text.clone();

    let st_dismiss = store.clone();
    let tid_dismiss = tid.clone();

    let mut header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .flex_1()
                .child(icon(IconKind::Sparkles, 14.0, pal.accent_fg))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.accent_fg)
                        .child("LuxPilot"),
                )
                .when_some(prop_chip, |el, chip| {
                    el.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded_full()
                            .bg(pal.surface2)
                            .text_size(px(10.5))
                            .text_color(pal.text2)
                            .truncate()
                            .child(chip),
                    )
                })
                .when(!privacy_ok, |el| {
                    el.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded_full()
                            .bg(hexa(0xf59e0b, 0.16))
                            .text_size(px(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.amber)
                            .child(t(lang, "Cần kiểm tra nội dung", "Review before sending")),
                    )
                }),
        );

    let mut actions = div().flex().items_center().gap(px(4.0)).flex_shrink_0();
    actions = actions
        .child(
            div()
                .id("luxpilot-btn-insert")
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .bg(pal.accent_soft)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.accent_fg)
                .cursor_pointer()
                .hover(move |s| s.bg(hexa(pal.accent_rgb, 0.25)))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let next = text_insert.clone();
                    st_insert.update(cx, |s, cx| {
                        s.draft = next.clone();
                        s.sync_active_draft(chat_actions::now_ms());
                        if !inq_insert.is_empty() {
                            s.luxpilot_feedback
                                .insert(tid_insert.clone(), (inq_insert.clone(), next.clone()));
                        }
                        s.luxpilot_suggestions.remove(&tid_insert);
                        cx.emit(AppEvent::ComposerSetDraft(next));
                        cx.emit(AppEvent::FocusComposer);
                        cx.notify();
                    });
                })
                .child(t(lang, "Chèn nháp", "Insert")),
        )
        .when(privacy_ok, |el| {
            el.child(
                div()
                    .id("luxpilot-btn-send")
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .bg(pal.accent)
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.accent_ink)
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.accent2))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        st_send.update(cx, |s, cx| {
                            if !inq_send.is_empty() {
                                s.luxpilot_feedback.insert(
                                    tid_send.clone(),
                                    (inq_send.clone(), text_send.clone()),
                                );
                            }
                            s.luxpilot_suggestions.remove(&tid_send);
                            cx.notify();
                        });
                        chat_actions::send_text_payload(st_send.clone(), text_send.clone(), None, cx);
                    })
                    .child(icon(IconKind::Send, 11.5, pal.accent_ink))
                    .child(t(lang, "Gửi ngay", "Send")),
            )
        })
        .child(
            div()
                .id("luxpilot-btn-copy")
                .size(px(24.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(pal.surface3))
                .tooltip(move |window, cx| {
                    Tooltip::new(t(lang, "Sao chép gợi ý", "Copy suggestion")).build(window, cx)
                })
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let ok = copy_to_clipboard(&text_copy);
                    st_copy.update(cx, |s, cx| {
                        let msg = if ok {
                            t(s.lang(), "Đã sao chép gợi ý", "Copied suggestion")
                        } else {
                            t(s.lang(), "Không sao chép được", "Copy failed")
                        };
                        s.show_toast(msg, !ok, cx);
                    });
                })
                .child(icon(IconKind::Copy, 13.0, pal.muted)),
        )
        .child(
            div()
                .id("luxpilot-btn-dismiss")
                .size(px(24.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(hexa(0xf05d67, 0.14)))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    st_dismiss.update(cx, |s, cx| {
                        s.luxpilot_suggestions.remove(&tid_dismiss);
                        cx.notify();
                    });
                })
                .child(icon(IconKind::Close, 13.0, pal.muted)),
        );

    header = header.child(actions);

    div()
        .id(SharedString::from(format!("luxpilot-bar-{tid}")))
        .w_full()
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(10.0))
        .bg(pal.panel2)
        .border_1()
        .border_color(pal.accent_border)
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(header)
        .child(
            div()
                .text_size(px(12.5))
                .text_color(pal.text)
                .line_height(px(17.5))
                .child(reply_text),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Localhost HTTP/1.1 Bridge Server (127.0.0.1:8766)
// ---------------------------------------------------------------------------

struct ParsedHttpRequest {
    method: String,
    path: String,
    query: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

async fn read_http_request(stream: &mut TcpStream) -> Result<ParsedHttpRequest, String> {
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 2048];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if buf.len() >= MAX_HTTP_HEADER_BYTES {
            return Err("headers too large".into());
        }
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut tmp))
            .await
            .map_err(|_| "read timeout".to_string())?
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("eof".into());
        }
        buf.extend_from_slice(&tmp[..n]);
    };

    let head_str = std::str::from_utf8(&buf[..header_end]).map_err(|_| "invalid utf8 headers")?;
    let mut lines = head_str.split("\r\n");
    let req_line = lines.next().ok_or("missing request line")?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next().ok_or("missing method")?.to_ascii_uppercase();
    let raw_target = parts.next().ok_or("missing target")?;
    let (path, query) = match raw_target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (raw_target.to_string(), String::new()),
    };

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_len = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if content_len > MAX_HTTP_BODY_BYTES {
        return Err("body too large".into());
    }

    let body_start = header_end + 4;
    let mut body = Vec::with_capacity(content_len);
    body.extend_from_slice(&buf[body_start..]);
    while body.len() < content_len {
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut tmp))
            .await
            .map_err(|_| "body timeout".to_string())?
            .map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        let take = n.min(content_len - body.len());
        body.extend_from_slice(&tmp[..take]);
    }
    body.truncate(content_len);

    Ok(ParsedHttpRequest {
        method,
        path,
        query,
        headers,
        body,
    })
}

async fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    origin: Option<&str>,
    body: &[u8],
) {
    let cors = origin
        .filter(|o| is_loopback_origin(o))
        .map(|o| {
            format!(
                "Access-Control-Allow-Origin: {o}\r\nAccess-Control-Allow-Headers: Authorization, Content-Type\r\nAccess-Control-Allow-Methods: GET, PUT, POST, OPTIONS\r\nVary: Origin\r\n"
            )
        })
        .unwrap_or_default();
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n{cors}\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes()).await;
    if !body.is_empty() {
        let _ = stream.write_all(body).await;
    }
    let _ = stream.flush().await;
}

fn json_bytes(v: &Value) -> Vec<u8> {
    serde_json::to_vec(v).unwrap_or_else(|_| b"{}".to_vec())
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn auth_bearer_matches(headers: &HashMap<String, String>, expected_token: &str) -> bool {
    let Some(auth) = headers.get("authorization") else {
        return false;
    };
    let Some(given) = auth
        .strip_prefix("Bearer ")
        .or_else(|| auth.strip_prefix("bearer "))
        .map(str::trim)
    else {
        return false;
    };
    ct_eq(given.as_bytes(), expected_token.as_bytes())
}

fn parse_query_params(query: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        out.insert(percent_decode(k), percent_decode(v));
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (
                    (bytes[i + 1] as char).to_digit(16),
                    (bytes[i + 2] as char).to_digit(16),
                ) {
                    out.push(((hi << 4) | lo) as u8);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

async fn handle_http_conn(mut stream: TcpStream, rt: RuntimeState, token: String) {
    let req = match read_http_request(&mut stream).await {
        Ok(r) => r,
        Err(_) => return,
    };

    let origin = req.headers.get("origin").map(String::as_str);
    if let Some(orig) = origin {
        if !is_loopback_origin(orig) {
            let err = json_bytes(&json!({ "ok": false, "error": "foreign origin rejected" }));
            write_http_response(&mut stream, 403, "Forbidden", None, &err).await;
            return;
        }
    }

    if req.method == "OPTIONS" {
        write_http_response(&mut stream, 204, "No Content", origin, b"").await;
        return;
    }

    if req.method == "GET" && req.path == "/api/bridge/health" {
        let cfg = current_config();
        let active_routes = cfg
            .routes
            .iter()
            .filter(|r| r.mode != RouteMode::Ignore)
            .count();
        let body = json_bytes(&json!({
            "ok": true,
            "tool": "LuxPilot",
            "version": "0.1.0",
            "logged_in": api::is_logged_in(),
            "routes_active": active_routes,
        }));
        write_http_response(&mut stream, 200, "OK", origin, &body).await;
        return;
    }

    if !auth_bearer_matches(&req.headers, &token) {
        let err = json_bytes(&json!({ "ok": false, "error": "unauthorized" }));
        write_http_response(&mut stream, 401, "Unauthorized", origin, &err).await;
        return;
    }

    let (status, reason, body) = dispatch_authenticated_route(&rt, &req).await;
    write_http_response(&mut stream, status, reason, origin, &body).await;
}

#[derive(Deserialize)]
struct UpdateRoutesPayload {
    default_1on1_mode: Option<DefaultOneOnOneMode>,
    auto_read_labels: Option<Vec<String>>,
    auto_reply_labels: Option<Vec<String>>,
    routes: Option<Vec<GroupRoute>>,
}

#[derive(Deserialize)]
struct BridgeSendPayload {
    thread_id: String,
    text: String,
    #[allow(dead_code)]
    inquiry_id: Option<String>,
}

async fn dispatch_authenticated_route(
    rt: &RuntimeState,
    req: &ParsedHttpRequest,
) -> (u16, &'static str, Vec<u8>) {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/bridge/threads") => {
            let cfg = current_config();
            let label_state = api::cached_labels();
            let threads = tokio::task::spawn_blocking(api::threads_local_instant)
                .await
                .unwrap_or_default();
            let items: Vec<ThreadCatalogItem> = threads
                .into_iter()
                .filter(|th| !th.id.trim().is_empty() && !th.cloud)
                .map(|th| {
                    let labels = label_names_for_thread(&label_state.labels, &th.id, &th.label_ids);
                    let route = resolve_route_with_labels(&cfg, &th.id, &th.name, th.group, &labels);
                    ThreadCatalogItem {
                        group_id: th.id,
                        group_name: th.name,
                        is_group: th.group,
                        routed_mode: route.mode,
                        owner_label: route.owner_label,
                        source_tag: route.source_tag,
                        last_ts: th.last_ts,
                        labels,
                    }
                })
                .collect();
            (200, "OK", serde_json::to_vec(&items).unwrap_or_else(|_| b"[]".to_vec()))
        }
        ("GET", "/api/bridge/routes") => {
            let cfg = current_config();
            (200, "OK", serde_json::to_vec(&cfg).unwrap_or_else(|_| b"{}".to_vec()))
        }
        ("PUT", "/api/bridge/routes") => {
            let Ok(patch) = serde_json::from_slice::<UpdateRoutesPayload>(&req.body) else {
                return (400, "Bad Request", json_bytes(&json!({ "ok": false, "error": "invalid routes JSON" })));
            };
            let cfg_cache = rt.cfg.clone();
            let saved = tokio::task::spawn_blocking(move || {
                mutate_and_save_config_at(&config_path(), &cfg_cache, move |cfg| {
                    if let Some(m) = patch.default_1on1_mode {
                        cfg.default_1on1_mode = m;
                    }
                    if let Some(al) = patch.auto_read_labels {
                        cfg.auto_read_labels = al;
                    }
                    if let Some(ar) = patch.auto_reply_labels {
                        cfg.auto_reply_labels = ar;
                    }
                    if let Some(routes) = patch.routes {
                        cfg.routes = routes;
                    }
                })
            })
            .await;

            match saved {
                Ok(Ok(cfg_out)) => (200, "OK", serde_json::to_vec(&cfg_out).unwrap_or_else(|_| b"{}".to_vec())),
                Ok(Err(msg)) => {
                    (500, "Internal Server Error", json_bytes(&json!({ "ok": false, "error": msg })))
                }
                Err(e) => {
                    (500, "Internal Server Error", json_bytes(&json!({ "ok": false, "error": e.to_string() })))
                }
            }
        }
        ("GET", "/api/bridge/recalls") => {
            if !api::is_logged_in() {
                return (503, "Service Unavailable", json_bytes(&json!({ "ok": false, "error": "zalo session not logged in" })));
            }
            let params = parse_query_params(&req.query);
            let since_ts = params.get("since_ts").and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
            let snapshot: Vec<RecallEvent> = rt
                .recalls
                .lock()
                .map(|ring| ring.iter().filter(|e| e.recalled_at_ms > since_ts).cloned().collect())
                .unwrap_or_default();
            let cfg = current_config();
            let allowed = tokio::task::spawn_blocking(move || {
                let label_state = api::cached_labels();
                let mut cache: HashMap<String, bool> = HashMap::new();
                snapshot
                    .into_iter()
                    .filter(|ev| {
                        *cache.entry(ev.thread_id.clone()).or_insert_with(|| {
                            let is_group = api::luxpilot_is_group(&ev.thread_id);
                            let tname = api::thread_name_from_db(&ev.thread_id).unwrap_or_default();
                            let thread_labels = label_names_for_thread(&label_state.labels, &ev.thread_id, &[]);
                            resolve_route_with_labels(&cfg, &ev.thread_id, &tname, is_group, &thread_labels).mode
                                != RouteMode::Ignore
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default();
            (200, "OK", json_bytes(&json!({ "ok": true, "items": allowed })))
        }
        ("GET", "/api/bridge/messages") => {
            if !api::is_logged_in() {
                return (503, "Service Unavailable", json_bytes(&json!({ "ok": false, "error": "zalo session not logged in" })));
            }
            let params = parse_query_params(&req.query);
            let tid = params.get("thread_id").map(|s| s.trim().to_string()).unwrap_or_default();
            if tid.is_empty() {
                return (400, "Bad Request", json_bytes(&json!({ "ok": false, "error": "missing thread_id" })));
            }
            let since_ts = params.get("since_ts").and_then(|s| s.parse::<i64>().ok()).filter(|&v| v > 0);
            let before_ts = params.get("before_ts").and_then(|s| s.parse::<i64>().ok()).filter(|&v| v > 0);
            let limit = params
                .get("limit")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(50)
                .clamp(1, 100);

            let cfg = current_config();
            let tid_q = tid.clone();
            let res = tokio::task::spawn_blocking(move || {
                let is_group = api::luxpilot_is_group(&tid_q);
                let tname = api::thread_name_from_db(&tid_q).unwrap_or_default();
                let label_state = api::cached_labels();
                let thread_labels = label_names_for_thread(&label_state.labels, &tid_q, &[]);
                let route = resolve_route_with_labels(&cfg, &tid_q, &tname, is_group, &thread_labels);
                if route.mode == RouteMode::Ignore {
                    return Err((403u16, "Forbidden", "thread is routed as ignore".to_string()));
                }
                let msgs = api::luxpilot_history_local(&tid_q, before_ts, since_ts, limit)
                    .map_err(|e| (500u16, "Internal Server Error", e))?;
                let items: Vec<ZaloMessageEnvelope> = msgs
                    .iter()
                    .map(|m| message_to_envelope(&tid_q, is_group, &route, m))
                    .collect();
                Ok((route.mode, items))
            })
            .await;

            match res {
                Ok(Ok((mode, items))) => (
                    200,
                    "OK",
                    json_bytes(&json!({
                        "ok": true,
                        "thread_id": tid,
                        "routed_mode": mode,
                        "items": items,
                    })),
                ),
                Ok(Err((code, reason, msg))) => (code, reason, json_bytes(&json!({ "ok": false, "error": msg }))),
                Err(e) => (500, "Internal Server Error", json_bytes(&json!({ "ok": false, "error": e.to_string() }))),
            }
        }
        ("POST", "/api/bridge/send") => {
            if !api::is_logged_in() {
                return (503, "Service Unavailable", json_bytes(&json!({ "ok": false, "error": "zalo session not logged in" })));
            }
            let Ok(payload) = serde_json::from_slice::<BridgeSendPayload>(&req.body) else {
                return (400, "Bad Request", json_bytes(&json!({ "ok": false, "error": "invalid JSON body" })));
            };
            let tid = payload.thread_id.trim().to_string();
            let text = payload.text.trim().to_string();
            if tid.is_empty() || text.is_empty() {
                return (400, "Bad Request", json_bytes(&json!({ "ok": false, "error": "thread_id and text are required" })));
            }
            if text.chars().count() > MAX_SEND_TEXT_CHARS {
                return (400, "Bad Request", json_bytes(&json!({ "ok": false, "error": "text exceeds 4000 characters" })));
            }

            let cfg = current_config();
            let tid_chk = tid.clone();
            let allowed = tokio::task::spawn_blocking(move || {
                let is_group = api::luxpilot_is_group(&tid_chk);
                let tname = api::thread_name_from_db(&tid_chk).unwrap_or_default();
                let label_state = api::cached_labels();
                let thread_labels = label_names_for_thread(&label_state.labels, &tid_chk, &[]);
                resolve_route_with_labels(&cfg, &tid_chk, &tname, is_group, &thread_labels).mode
                    == RouteMode::CustomerChat
            })
            .await
            .unwrap_or(false);

            if !allowed {
                return (
                    403,
                    "Forbidden",
                    json_bytes(&json!({ "ok": false, "error": "send allowed only on customer_chat routes" })),
                );
            }

            if let Ok(mut lim) = rt.rate_limiter.lock() {
                if let Err(wait_ms) = lim.check_and_record(Instant::now()) {
                    return (
                        429,
                        "Too Many Requests",
                        json_bytes(&json!({ "ok": false, "error": "rate limit exceeded", "retry_after_ms": wait_ms })),
                    );
                }
            }

            match api::send_text(&tid, &text).await {
                Ok((client_id, message_id)) => {
                    let _ = rt.ui_tx.send((
                        "luxpilot-sent".to_string(),
                        json!({
                            "thread_id": tid,
                            "text": text,
                            "client_id": client_id,
                            "message_id": message_id,
                        }),
                    ));
                    (
                        200,
                        "OK",
                        json_bytes(&json!({
                            "ok": true,
                            "client_id": client_id,
                            "message_id": message_id,
                        })),
                    )
                }
                Err(e) => (502, "Bad Gateway", json_bytes(&json!({ "ok": false, "error": e }))),
            }
        }
        _ => (404, "Not Found", json_bytes(&json!({ "ok": false, "error": "not found" }))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_language_settings_default_and_override_message_language() {
        let default: LuxPilotConfig = serde_json::from_value(json!({})).unwrap();
        assert_eq!(default.reply_language.code("Is this available?"), "vi");

        for (setting, message) in [("vi", "Is this available?"), ("en", "Căn này còn không?")] {
            let cfg: LuxPilotConfig =
                serde_json::from_value(json!({"reply_language": setting})).unwrap();
            assert_eq!(cfg.reply_language.code(message), setting);
            assert_eq!(
                serde_json::to_value(cfg).unwrap()["reply_language"],
                setting
            );
        }
    }

    #[test]
    fn auto_reply_language_detects_english_and_defaults_to_vietnamese() {
        let cfg: LuxPilotConfig =
            serde_json::from_value(json!({"reply_language": "auto"})).unwrap();
        assert_eq!(cfg.reply_language.code("Can I book a viewing?"), "en");
        assert_eq!(cfg.reply_language.code("Thanks!"), "en");
        assert_eq!(cfg.reply_language.code("Is this ở Hà Nội?"), "vi");
        assert_eq!(cfg.reply_language.code("Can nay con khong?"), "vi");
        assert_eq!(cfg.reply_language.code("Da\u{0323}"), "vi");
        assert_eq!(cfg.reply_language.code("Ok"), "vi");
        assert_eq!(cfg.reply_language.code("👍"), "vi");
        assert_eq!(serde_json::to_value(cfg).unwrap()["reply_language"], "auto");
    }

    #[test]
    fn loopback_validation_blocks_remote_hosts() {
        assert_eq!(
            validate_loopback_base_url("http://127.0.0.1:8765/").unwrap(),
            "http://127.0.0.1:8765"
        );
        assert!(validate_loopback_base_url("http://localhost:8765").is_ok());
        assert!(validate_loopback_base_url("http://[::1]:8765").is_ok());
        assert!(validate_loopback_base_url("https://127.0.0.1:8765").is_err());
        assert!(validate_loopback_base_url("http://192.168.1.20:8765").is_err());
        assert!(validate_loopback_base_url("http://example.com:8765").is_err());

        assert!(validate_loopback_bind("127.0.0.1:8766").is_ok());
        assert!(validate_loopback_bind("[::1]:8766").is_ok());
        assert!(validate_loopback_bind("0.0.0.0:8766").is_err());

        assert!(is_loopback_origin("http://127.0.0.1:8765"));
        assert!(is_loopback_origin("http://localhost:3000"));
        assert!(!is_loopback_origin("https://evil.example"));
    }

    #[test]
    fn route_resolution_prefers_id_then_name_then_1on1_default() {
        let cfg = LuxPilotConfig {
            enabled: true,
            default_1on1_mode: DefaultOneOnOneMode::Ignore,
            routes: vec![
                GroupRoute {
                    group_id: "511554".into(),
                    group_name: "Kho CG".into(),
                    owner_label: "Anh Minh".into(),
                    source_tag: "zalo_minh_cg".into(),
                    mode: RouteMode::IngestRoom,
                },
                GroupRoute {
                    group_id: "".into(),
                    group_name: "Khách Lan".into(),
                    owner_label: "".into(),
                    source_tag: "zalo_vip".into(),
                    mode: RouteMode::CustomerChat,
                },
            ],
            ..Default::default()
        };

        let r1 = resolve_route(&cfg, "511554", "Renamed CG", true);
        assert_eq!(r1.mode, RouteMode::IngestRoom);
        assert_eq!(r1.owner_label, "Anh Minh");
        assert_eq!(r1.source_tag, "zalo_minh_cg");

        let r2 = resolve_route(&cfg, "999888", "  khách lan ", false);
        assert_eq!(r2.mode, RouteMode::CustomerChat);
        assert_eq!(r2.source_tag, "zalo_vip");

        let r3 = resolve_route(&cfg, "777777", "Random Group", true);
        assert_eq!(r3.mode, RouteMode::Ignore);

        let mut cfg_1on1 = cfg.clone();
        cfg_1on1.default_1on1_mode = DefaultOneOnOneMode::CustomerChat;
        let r4 = resolve_route(&cfg_1on1, "100001", "Khách mới", false);
        assert_eq!(r4.mode, RouteMode::CustomerChat);
        let r5 = resolve_route(&cfg_1on1, "777777", "Random Group", true);
        assert_eq!(r5.mode, RouteMode::Ignore);
    }

    #[test]
    fn dedup_ring_evicts_oldest_at_cap() {
        let mut ring = DedupRing::default();
        for i in 0..DEDUP_CAP {
            assert!(ring.insert_if_new(format!("k:{i}")));
            assert!(!ring.insert_if_new(format!("k:{i}")));
        }
        assert!(ring.insert_if_new("k:new".into()));
        assert!(ring.insert_if_new("k:0".into()));
    }

    #[test]
    fn rate_limiter_enforces_spacing_and_minute_budget() {
        let mut lim = SendRateLimiter::default();
        let t0 = Instant::now();
        assert!(lim.check_and_record(t0).is_ok());
        assert!(lim.check_and_record(t0 + Duration::from_millis(500)).is_err());

        for i in 1..SEND_MAX_PER_MIN {
            assert!(lim.check_and_record(t0 + Duration::from_secs(i as u64 * 2)).is_ok());
        }
        assert!(lim
            .check_and_record(t0 + Duration::from_secs(SEND_MAX_PER_MIN as u64 * 2))
            .is_err());
        assert!(lim.check_and_record(t0 + Duration::from_secs(62)).is_ok());
    }

    #[test]
    fn bearer_check_uses_constant_time_match() {
        let mut headers = HashMap::new();
        assert!(!auth_bearer_matches(&headers, "secret-token-value-123456"));
        headers.insert("authorization".into(), "Bearer wrong".into());
        assert!(!auth_bearer_matches(&headers, "secret-token-value-123456"));
        headers.insert("authorization".into(), "Bearer secret-token-value-123456".into());
        assert!(auth_bearer_matches(&headers, "secret-token-value-123456"));
    }

    #[test]
    fn query_param_parser_decodes_encoded_values() {
        let params = parse_query_params("thread_id=511%20554&since_ts=1700000000000&limit=50");
        assert_eq!(params.get("thread_id").map(String::as_str), Some("511 554"));
        assert_eq!(params.get("since_ts").map(String::as_str), Some("1700000000000"));
        assert_eq!(params.get("limit").map(String::as_str), Some("50"));
    }

    #[test]
    fn permission_cycle_and_apply_route_mode() {
        assert_eq!(RouteMode::Ignore.next_permission(), RouteMode::IngestRoom);
        assert_eq!(RouteMode::IngestRoom.next_permission(), RouteMode::CustomerChat);
        assert_eq!(RouteMode::CustomerChat.next_permission(), RouteMode::Ignore);

        let mut cfg = LuxPilotConfig {
            default_1on1_mode: DefaultOneOnOneMode::CustomerChat,
            ..Default::default()
        };
        assert!(!cfg.enabled);

        // New thread: Off -> Read sets enabled=true and default muse_export tag.
        apply_thread_route_mode(&mut cfg, "t1", "Recruiter A", RouteMode::IngestRoom);
        assert!(cfg.enabled);
        assert_eq!(cfg.routes.len(), 1);
        assert_eq!(cfg.routes[0].mode, RouteMode::IngestRoom);
        assert_eq!(cfg.routes[0].source_tag, "muse_export");

        // Custom owner/source_tag are preserved across cycles.
        cfg.routes[0].owner_label = "Anh Minh".into();
        cfg.routes[0].source_tag = "custom_tag".into();
        apply_thread_route_mode(&mut cfg, "t1", "Recruiter A (Renamed)", RouteMode::CustomerChat);
        assert_eq!(cfg.routes[0].mode, RouteMode::CustomerChat);
        assert_eq!(cfg.routes[0].owner_label, "Anh Minh");
        assert_eq!(cfg.routes[0].source_tag, "custom_tag");
        assert_eq!(cfg.routes[0].group_name, "Recruiter A (Renamed)");

        // Explicit Off persists and overrides `default_1on1_mode: CustomerChat`.
        apply_thread_route_mode(&mut cfg, "t2", "Private Chat", RouteMode::Ignore);
        assert_eq!(resolve_route(&cfg, "t2", "Private Chat", false).mode, RouteMode::Ignore);
    }

    #[test]
    fn mutate_and_save_config_persists_atomically_and_updates_cache() {
        let dir = std::env::temp_dir().join(format!(
            "luxpilot-cfg-test-{}-{}",
            std::process::id(),
            now_epoch_ms()
        ));
        let path = dir.join(CONFIG_FILENAME);
        let cache = Arc::new(RwLock::new(ConfigCache::default()));

        let saved = mutate_and_save_config_at(&path, &cache, |cfg| {
            apply_thread_route_mode(cfg, "t_save", "Save Test", RouteMode::IngestRoom);
        })
        .unwrap();

        assert!(saved.enabled);
        let disk: LuxPilotConfig =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(disk, saved);

        let g = cache.read().unwrap();
        assert_eq!(g.cfg, saved);
        assert!(g.mtime.is_some());
        drop(g);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn label_names_for_thread_matches_ids_and_prefixed_conversations() {
        let labels = vec![
            api::ConvLabel {
                id: 1,
                text: "Nguồn phòng".into(),
                color: String::new(),
                conversations: vec!["g511554024108118419".into()],
            },
            api::ConvLabel {
                id: 2,
                text: "Khách VIP".into(),
                color: String::new(),
                conversations: vec!["u100099".into()],
            },
            api::ConvLabel {
                id: 3,
                text: "Khác".into(),
                color: String::new(),
                conversations: vec!["999".into()],
            },
        ];

        assert_eq!(
            label_names_for_thread(&labels, "511554024108118419", &[]),
            vec!["Nguồn phòng"]
        );
        assert_eq!(
            label_names_for_thread(&labels, "100099", &[]),
            vec!["Khách VIP"]
        );
        assert_eq!(
            label_names_for_thread(&labels, "42", &[3]),
            vec!["Khác"]
        );
        assert!(label_names_for_thread(&labels, "777", &[]).is_empty());
    }

    #[test]
    fn auto_read_labels_respects_unicode_case_and_explicit_route_overrides() {
        let cfg = LuxPilotConfig {
            auto_read_labels: vec!["Nguồn phòng".into()],
            routes: vec![
                GroupRoute {
                    group_id: "g_off".into(),
                    group_name: "Muted Group".into(),
                    owner_label: String::new(),
                    source_tag: String::new(),
                    mode: RouteMode::Ignore,
                },
                GroupRoute {
                    group_id: "g_reply".into(),
                    group_name: "Reply Group".into(),
                    owner_label: "Broker".into(),
                    source_tag: "manual_reply".into(),
                    mode: RouteMode::CustomerChat,
                },
            ],
            ..Default::default()
        };

        // Vietnamese case-insensitive label match auto-routes to IngestRoom with matched label as source_tag.
        let auto = resolve_route_with_labels(
            &cfg,
            "g_auto",
            "CCMN Cầu Giấy",
            true,
            &["nguồn PHÒNG".into()],
        );
        assert_eq!(auto.mode, RouteMode::IngestRoom);
        assert_eq!(auto.source_tag, "nguồn PHÒNG");

        // Explicit AI: Off overrides auto_read_labels.
        let off = resolve_route_with_labels(
            &cfg,
            "g_off",
            "Muted Group",
            true,
            &["Nguồn phòng".into()],
        );
        assert_eq!(off.mode, RouteMode::Ignore);

        // Explicit AI: Reply overrides auto_read_labels.
        let reply = resolve_route_with_labels(
            &cfg,
            "g_reply",
            "Reply Group",
            true,
            &["Nguồn phòng".into()],
        );
        assert_eq!(reply.mode, RouteMode::CustomerChat);
        assert_eq!(reply.source_tag, "manual_reply");

        // Unmatched label falls back to Ignore.
        let none = resolve_route_with_labels(
            &cfg,
            "g_other",
            "Random Group",
            true,
            &["Bạn bè".into()],
        );
        assert_eq!(none.mode, RouteMode::Ignore);
    }

    #[test]
    fn toggle_auto_read_label_unicode_case_insensitive_and_preserves_routes() {
        let mut cfg = LuxPilotConfig {
            enabled: false,
            routes: vec![
                GroupRoute {
                    group_id: "g_off".into(),
                    group_name: "Muted".into(),
                    owner_label: String::new(),
                    source_tag: String::new(),
                    mode: RouteMode::Ignore,
                },
                GroupRoute {
                    group_id: "g_reply".into(),
                    group_name: "Customer".into(),
                    owner_label: "Lead".into(),
                    source_tag: "vip".into(),
                    mode: RouteMode::CustomerChat,
                },
            ],
            ..Default::default()
        };

        // Blank label is ignored.
        assert_eq!(cycle_auto_label_mode(&mut cfg, "   "), RouteMode::Ignore);
        assert!(!cfg.enabled);
        assert!(cfg.auto_read_labels.is_empty());
        assert!(cfg.auto_reply_labels.is_empty());

        // Off -> Read enables cfg.enabled and stores trimmed label name.
        assert_eq!(cycle_auto_label_mode(&mut cfg, "  Nguồn phòng  "), RouteMode::IngestRoom);
        assert!(cfg.enabled);
        assert_eq!(label_auto_mode(&cfg, "nguồn PHÒNG"), RouteMode::IngestRoom);
        assert_eq!(cfg.auto_read_labels, vec!["Nguồn phòng".to_string()]);
        assert!(cfg.auto_reply_labels.is_empty());

        // Explicit route overrides still win while label auto-read is active.
        let auto = resolve_route_with_labels(&cfg, "g_new", "CCMN", true, &["nguồn PHÒNG".into()]);
        assert_eq!(auto.mode, RouteMode::IngestRoom);
        let off = resolve_route_with_labels(&cfg, "g_off", "Muted", true, &["Nguồn phòng".into()]);
        assert_eq!(off.mode, RouteMode::Ignore);
        let reply =
            resolve_route_with_labels(&cfg, "g_reply", "Customer", true, &["Nguồn phòng".into()]);
        assert_eq!(reply.mode, RouteMode::CustomerChat);
        assert_eq!(reply.source_tag, "vip");

        // Read -> Reply moves label to auto_reply_labels and resolves to CustomerChat.
        assert_eq!(cycle_auto_label_mode(&mut cfg, "  nguồn PHÒNG  "), RouteMode::CustomerChat);
        assert!(cfg.auto_read_labels.is_empty());
        assert_eq!(cfg.auto_reply_labels, vec!["nguồn PHÒNG".to_string()]);
        let auto_reply =
            resolve_route_with_labels(&cfg, "g_new", "CCMN", true, &["Nguồn phòng".into()]);
        assert_eq!(auto_reply.mode, RouteMode::CustomerChat);
        // Explicit Off still wins over auto_reply_labels.
        assert_eq!(
            resolve_route_with_labels(&cfg, "g_off", "Muted", true, &["Nguồn phòng".into()]).mode,
            RouteMode::Ignore
        );

        // Reply -> Off clears label and preserves explicit routes & enabled.
        assert_eq!(cycle_auto_label_mode(&mut cfg, "Nguồn phòng"), RouteMode::Ignore);
        assert!(cfg.auto_read_labels.is_empty());
        assert!(cfg.auto_reply_labels.is_empty());
        assert!(cfg.enabled);
        assert_eq!(cfg.routes.len(), 2);
    }

    #[test]
    fn set_customer_note_inserts_updates_and_removes_blank() {
        let mut cfg = LuxPilotConfig::default();
        set_customer_note(&mut cfg, "  t1  ", "  Ngân sách 6-7tr  ");
        assert_eq!(cfg.customer_notes.get("t1").map(String::as_str), Some("Ngân sách 6-7tr"));
        set_customer_note(&mut cfg, "t1", "Ngân sách 7-8tr, có mèo");
        assert_eq!(cfg.customer_notes.get("t1").map(String::as_str), Some("Ngân sách 7-8tr, có mèo"));
        set_customer_note(&mut cfg, "t1", "   ");
        assert!(!cfg.customer_notes.contains_key("t1"));
        set_customer_note(&mut cfg, "   ", "ignored");
        assert!(cfg.customer_notes.is_empty());
    }

    #[test]
    fn build_suggest_request_body_includes_optional_fields_only_when_present() {
        let mut cfg = LuxPilotConfig::default();
        let plain = build_suggest_request_body(
            &cfg,
            "t1",
            "u1",
            "Lan",
            "Căn này còn không?",
            vec!["Khách: Căn này còn không?".into()],
            Some("   "),
        );
        let obj = plain.as_object().unwrap();
        assert!(!obj.contains_key("custom_instructions"));
        assert!(!obj.contains_key("customer_note"));
        assert!(!obj.contains_key("steering_prompt"));

        cfg.custom_instructions = "  Xưng em - anh/chị  ".into();
        cfg.customer_notes.insert("t1".into(), "  Q.Bình Thạnh, nuôi mèo  ".into());
        let rich = build_suggest_request_body(
            &cfg,
            "t1",
            "u1",
            "Lan",
            "Ok em",
            vec![],
            Some("  hỏi lịch xem nhà tối nay  "),
        );
        assert_eq!(rich["custom_instructions"], "Xưng em - anh/chị");
        assert_eq!(rich["customer_note"], "Q.Bình Thạnh, nuôi mèo");
        assert_eq!(rich["steering_prompt"], "hỏi lịch xem nhà tối nay");
    }

    #[test]
    fn record_recall_event_extracts_ids_and_deduplicates() {
        let mut ring = VecDeque::new();
        record_recall_event(
            &mut ring,
            &json!({"type": "recall", "thread_id": "t1", "ids": ["m1", 2, ""]}),
            1000,
        );
        record_recall_event(
            &mut ring,
            &json!({"type": "recall", "thread_id": "t1", "ids": ["m1", "m3"]}),
            2000,
        );
        assert_eq!(ring.len(), 3);
        assert_eq!(ring[0].message_id, "m1");
        assert_eq!(ring[0].recalled_at_ms, 1000);
        assert_eq!(ring[1].message_id, "2");
        assert_eq!(ring[2].message_id, "m3");
        assert_eq!(ring[2].recalled_at_ms, 2000);
    }
}
