use crate::proxy::{
    build_http_client_for_module, load_proxy_config, proxy_fingerprint_for_module, ProxyModule,
};
use crate::{default_pool_info, get_config_path, get_pool_info_path, get_userdata_dir};
use chrono::{SecondsFormat, Utc};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tauri::http::{header, Method, Request, Response, StatusCode};
use tauri::{command, AppHandle, Emitter, UriSchemeResponder};
use tokio::sync::{Mutex, OnceCell, RwLock, Semaphore};
use tokio::task::JoinSet;

const USER_AGENT: &str = "Endfield-Gacha-Metadata/1.0";
const PROBE_TIMEOUT_SECS: u64 = 8;
const DOWNLOAD_TIMEOUT_SECS: u64 = 20;
const PREFETCH_CONCURRENCY: usize = 6;
const METADATA_PREFETCH_PROGRESS_EVENT: &str = "metadata-prefetch-progress";

const CORE_DATA_MODULES: &[&str] = &[
    "characters",
    "weapons",
    "character_pools",
    "weapon_pools",
];

struct BuiltinSourceDef {
    id: &'static str,
    name: &'static str,
    base_url: &'static str,
}

const BUILTIN_SOURCES: &[BuiltinSourceDef] = &[
    BuiltinSourceDef {
        id: "arkmetadata-github",
        name: "ArkMetaData (Github)",
        base_url: "https://raw.githubusercontent.com/bhaoo/ArkMetaData/refs/heads/main"
    },
    BuiltinSourceDef {
        id: "arkmetadata-gitee",
        name: "ArkMetaData (Gitee)",
        base_url: "https://raw.giteeusercontent.com/Bhao/ArkMetaData/raw/main"
    }
];

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);
static METADATA_MANAGER: OnceLock<MetadataManager> = OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataSourceConfig {
    pub id: String,
    pub name: String,
    pub base_url: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub builtin: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataConfig {
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "default_selected_source_id")]
    pub selected_source_id: String,
    #[serde(default)]
    pub disabled_builtin_ids: Vec<String>,
    #[serde(default)]
    pub custom_sources: Vec<MetadataSourceConfig>,
}

impl Default for MetadataConfig {
    fn default() -> Self {
        Self {
            mode: default_mode(),
            selected_source_id: default_selected_source_id(),
            disabled_builtin_ids: Vec::new(),
            custom_sources: Vec::new(),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_mode() -> String {
    "auto".to_string()
}

fn default_selected_source_id() -> String {
    BUILTIN_SOURCES
        .first()
        .map(|s| s.id.to_string())
        .unwrap_or_default()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestFileEntryV2 {
    pub scope: String,
    pub kind: String,
    pub module: String,
    pub path: String,
    pub mime_type: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default)]
    pub record_count: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestScopeSummaryV2 {
    pub data_checksum: String,
    pub data_count: u64,
    pub image_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestScopesV2 {
    pub endfield: ManifestScopeSummaryV2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestV2 {
    pub schema_version: u32,
    pub package_version: String,
    pub generated_at: String,
    pub metadata_checksum: String,
    pub scopes: ManifestScopesV2,
    pub files: Vec<ManifestFileEntryV2>,
}

#[derive(Debug, Clone, Deserialize)]
struct CharacterAssets {
    #[serde(default)]
    icon: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct CharacterRecord {
    id: String,
    #[serde(default)]
    rarity: i32,
    #[serde(default)]
    assets: Option<CharacterAssets>,
}

#[derive(Debug, Clone, Deserialize)]
struct WeaponAssets {
    #[serde(default)]
    icon: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct WeaponRecord {
    id: String,
    #[serde(default)]
    rarity: i32,
    #[serde(default)]
    assets: Option<WeaponAssets>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemotePoolRecord {
    id: String,
    #[serde(default)]
    pool_type: String,
    #[serde(default)]
    pool_name: HashMap<String, String>,
    #[serde(default)]
    up6_id: Option<String>,
}

#[derive(Debug, Clone)]
struct AssetEntry {
    rel_path: String,
    sha256: String,
    size: u64,
    mime_type: String,
}

#[derive(Debug, Clone, Default)]
struct MetadataIndex {
    manifest: Option<ManifestV2>,
    char6_icons: HashMap<String, AssetEntry>,
    weapon6_icons: HashMap<String, AssetEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceProbeResult {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub ok: bool,
    pub latency_ms: Option<u64>,
    pub package_version: Option<String>,
    pub error: Option<String>,
    pub checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct MetadataRuntimeState {
    #[serde(default)]
    active_source_id: String,
    #[serde(default)]
    active_source_name: String,
    #[serde(default)]
    last_checked_at: String,
    #[serde(default)]
    last_synced_at: String,
    #[serde(default)]
    last_error: String,
    #[serde(default)]
    source_probes: Vec<SourceProbeResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CacheStats {
    pub cached_count: usize,
    pub total_count: usize,
    pub cached_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataSnapshot {
    pub has_local_manifest: bool,
    pub package_version: String,
    pub generated_at: String,
    pub metadata_checksum: String,
    pub active_source_id: String,
    pub active_source_name: String,
    pub last_checked_at: String,
    pub last_synced_at: String,
    pub last_error: String,
    pub sources: Vec<MetadataSourceConfig>,
    pub source_probes: Vec<SourceProbeResult>,
    pub char_icon_hashes: HashMap<String, String>,
    pub weapon_icon_hashes: HashMap<String, String>,
    pub cache_stats: CacheStats,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckUpdateResult {
    pub has_update: bool,
    pub is_first_init: bool,
    pub local_version: String,
    pub remote_version: String,
    pub active_source_id: String,
    pub active_source_name: String,
    pub source_probes: Vec<SourceProbeResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncCoreResult {
    pub updated: bool,
    pub pool_info_updated: bool,
    pub pool_info_added: usize,
    pub pool_info_patched: usize,
    pub refreshed_images: usize,
    pub pruned_images: usize,
    pub snapshot: MetadataSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrefetchResult {
    pub total: usize,
    pub skipped: usize,
    pub downloaded: usize,
    pub failed: usize,
    pub downloaded_bytes: u64,
    pub snapshot: MetadataSnapshot,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PrefetchProgressPayload {
    completed: usize,
    total: usize,
    skipped: usize,
    downloaded: usize,
    failed: usize,
    downloaded_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestSourceResult {
    pub ok: bool,
    pub normalized_base_url: String,
    pub manifest_url: String,
    pub latency_ms: Option<u64>,
    pub package_version: Option<String>,
    pub file_count: Option<usize>,
    pub error: Option<String>,
}

type SingleflightCell = Arc<OnceCell<Result<Vec<u8>, String>>>;

struct MetadataManager {
    http_client: RwLock<Option<(String, Client)>>,
    index: RwLock<MetadataIndex>,
    index_loaded: RwLock<bool>,
    fallback_sources: RwLock<Vec<MetadataSourceConfig>>,
    inflight_assets: Mutex<HashMap<String, SingleflightCell>>,
}

impl MetadataManager {
    fn new() -> Self {
        Self {
            http_client: RwLock::new(None),
            index: RwLock::new(MetadataIndex::default()),
            index_loaded: RwLock::new(false),
            fallback_sources: RwLock::new(Vec::new()),
            inflight_assets: Mutex::new(HashMap::new()),
        }
    }

    async fn get_http_client(&self) -> Result<Client, String> {
        let cfg = load_proxy_config().unwrap_or_default();
        let fingerprint = proxy_fingerprint_for_module(&cfg, ProxyModule::Metadata);
        {
            let guard = self.http_client.read().await;
            if let Some((cached_fp, client)) = guard.as_ref() {
                if cached_fp == &fingerprint {
                    return Ok(client.clone());
                }
            }
        }

        let (client, next_fp) = build_http_client_for_module(
            USER_AGENT,
            Duration::from_secs(DOWNLOAD_TIMEOUT_SECS),
            ProxyModule::Metadata,
        )?;
        {
            let mut guard = self.http_client.write().await;
            *guard = Some((next_fp, client.clone()));
        }
        Ok(client)
    }

    fn global() -> &'static Self {
        METADATA_MANAGER.get_or_init(Self::new)
    }

    async fn ensure_loaded(&self) -> Result<(), String> {
        if *self.index_loaded.read().await {
            return Ok(());
        }
        let loaded = load_index_from_disk()?;
        {
            let mut guard = self.index.write().await;
            *guard = loaded;
        }
        {
            let mut flag = self.index_loaded.write().await;
            *flag = true;
        }
        Ok(())
    }

    async fn reload_from_disk(&self) -> Result<(), String> {
        let loaded = load_index_from_disk()?;
        {
            let mut guard = self.index.write().await;
            *guard = loaded;
        }
        {
            let mut flag = self.index_loaded.write().await;
            *flag = true;
        }
        Ok(())
    }

    async fn get_ordered_sources(&self) -> Result<Vec<MetadataSourceConfig>, String> {
        let config = load_metadata_config()?;
        let all_enabled: Vec<MetadataSourceConfig> = resolve_all_sources(&config)
            .into_iter()
            .filter(|s| s.enabled)
            .collect();

        if all_enabled.is_empty() {
            return Err("没有已启用的元数据源，请在设置页启用或添加数据源".to_string());
        }

        if config.mode == "manual" {
            let mut ordered = Vec::with_capacity(all_enabled.len());
            if let Some(selected) = all_enabled
                .iter()
                .find(|s| s.id == config.selected_source_id)
                .cloned()
            {
                ordered.push(selected);
            }
            for s in all_enabled {
                if !ordered.iter().any(|x| x.id == s.id) {
                    ordered.push(s);
                }
            }
            return Ok(ordered);
        }

        let cached = self.fallback_sources.read().await;
        if !cached.is_empty() {
            let mut ordered = Vec::with_capacity(all_enabled.len());
            for item in cached.iter() {
                if let Some(found) = all_enabled.iter().find(|s| s.id == item.id).cloned() {
                    ordered.push(found);
                }
            }
            for s in all_enabled {
                if !ordered.iter().any(|x| x.id == s.id) {
                    ordered.push(s);
                }
            }
            return Ok(ordered);
        }

        Ok(all_enabled)
    }

    async fn set_fallback_order(&self, ordered: Vec<MetadataSourceConfig>) {
        let mut guard = self.fallback_sources.write().await;
        *guard = ordered;
    }

    async fn download_bytes_with_failover(
        &self,
        rel_path: &str,
        expected_sha256: Option<&str>,
        lf_normalize_hash: bool,
        preferred_sources: Option<&[MetadataSourceConfig]>,
    ) -> Result<Vec<u8>, String> {
        let sources = match preferred_sources {
            Some(list) if !list.is_empty() => list.to_vec(),
            _ => self.get_ordered_sources().await?,
        };

        let client = self.get_http_client().await?;
        let clean_rel = rel_path.trim_start_matches('/');
        let mut errors = Vec::new();

        for source in &sources {
            let url = format!("{}/{}", source.base_url.trim_end_matches('/'), clean_rel);
            match fetch_bytes_once(&client, &url, Duration::from_secs(DOWNLOAD_TIMEOUT_SECS)).await {
                Ok(bytes) => {
                    if let Some(expected) = expected_sha256 {
                        let actual = if lf_normalize_hash {
                            sha256_lf_normalized(&bytes)
                        } else {
                            sha256_upper_hex(&bytes)
                        };
                        if !actual.eq_ignore_ascii_case(expected) {
                            errors.push(format!(
                                "[{}] SHA-256 校验失败 (期望 {}, 实际 {})",
                                source.name,
                                &expected[..expected.len().min(8)],
                                &actual[..actual.len().min(8)]
                            ));
                            continue;
                        }
                    }
                    return Ok(bytes);
                }
                Err(err) => {
                    errors.push(format!("[{}] {}", source.name, err));
                }
            }
        }

        Err(format!(
            "下载 {} 失败（已尝试 {} 个源）: {}",
            clean_rel,
            sources.len(),
            errors.join("；")
        ))
    }

    async fn get_or_fetch_asset(&self, entry: &AssetEntry) -> Result<Vec<u8>, String> {
        let disk_path = safe_asset_disk_path(&entry.rel_path)?;
        if disk_path.exists() {
            if let Ok(bytes) = tokio::fs::read(&disk_path).await {
                if !bytes.is_empty() {
                    return Ok(bytes);
                }
            }
        }

        let cell: SingleflightCell = {
            let mut inflight = self.inflight_assets.lock().await;
            inflight
                .entry(entry.rel_path.clone())
                .or_insert_with(|| Arc::new(OnceCell::new()))
                .clone()
        };

        let result = cell
            .get_or_init(|| async {
                if disk_path.exists() {
                    if let Ok(bytes) = tokio::fs::read(&disk_path).await {
                        if !bytes.is_empty() {
                            return Ok(bytes);
                        }
                    }
                }
                let bytes = self
                    .download_bytes_with_failover(
                        &entry.rel_path,
                        Some(&entry.sha256),
                        false,
                        None,
                    )
                    .await?;
                write_bytes_atomic(&disk_path, &bytes)?;
                Ok(bytes)
            })
            .await
            .clone();

        {
            let mut inflight = self.inflight_assets.lock().await;
            if let Some(existing) = inflight.get(&entry.rel_path) {
                if Arc::ptr_eq(existing, &cell) {
                    inflight.remove(&entry.rel_path);
                }
            }
        }

        result
    }
}

fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn get_metadata_root_dir() -> Result<PathBuf, String> {
    let dir = get_userdata_dir()?.join("metadata");
    if !dir.exists() {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    Ok(dir)
}

fn get_metadata_data_dir() -> Result<PathBuf, String> {
    let dir = get_metadata_root_dir()?.join("data");
    if !dir.exists() {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    Ok(dir)
}

fn get_metadata_assets_dir() -> Result<PathBuf, String> {
    let dir = get_metadata_root_dir()?.join("assets");
    if !dir.exists() {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    Ok(dir)
}

fn get_local_manifest_path() -> Result<PathBuf, String> {
    Ok(get_metadata_root_dir()?.join("manifest.json"))
}

fn get_runtime_state_path() -> Result<PathBuf, String> {
    Ok(get_metadata_root_dir()?.join("state.json"))
}

fn get_core_data_disk_path(module: &str) -> Result<PathBuf, String> {
    Ok(get_metadata_data_dir()?.join(format!("{}.json", module)))
}

fn safe_asset_disk_path(rel_path: &str) -> Result<PathBuf, String> {
    let normalized = rel_path.trim().replace('\\', "/");
    if normalized.is_empty() || normalized.starts_with('/') {
        return Err(format!("非法的资产相对路径: {}", rel_path));
    }

    let mut clean = PathBuf::new();
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            _ => return Err(format!("资产路径包含不允许的段: {}", rel_path)),
        }
    }

    if clean.as_os_str().is_empty() {
        return Err(format!("非法的资产相对路径: {}", rel_path));
    }

    Ok(get_metadata_assets_dir()?.join(clean))
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }

    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let tmp_path = path.with_file_name(format!(".{}.tmp.{}.{}", file_name, std::process::id(), seq));

    fs::write(&tmp_path, bytes).map_err(|e| format!("写入临时文件失败: {}", e))?;

    if let Err(first_err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(path);
        if let Err(second_err) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("原子替换文件失败: {} ({})", second_err, first_err));
        }
    }

    Ok(())
}

pub fn normalize_source_base_url(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("数据源 URL 不能为空".to_string());
    }

    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err("数据源 URL 必须以 http:// 或 https:// 开头".to_string());
    }

    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|e| format!("无效的 URL 格式: {}", e))?;
    if parsed.host_str().is_none() {
        return Err("URL 缺少有效的主机名".to_string());
    }

    let mut clean = trimmed.trim_end_matches('/').to_string();
    if clean.to_ascii_lowercase().ends_with("/manifest.json") {
        let cut = clean.len() - "/manifest.json".len();
        clean.truncate(cut);
        clean = clean.trim_end_matches('/').to_string();
    }

    if clean.is_empty() {
        return Err("数据源 URL 无效".to_string());
    }

    Ok(clean)
}

fn sha256_upper_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:X}", hasher.finalize())
}

fn sha256_lf_normalized(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => {
            let lf = text.replace("\r\n", "\n").replace('\r', "\n");
            sha256_upper_hex(lf.as_bytes())
        }
        Err(_) => sha256_upper_hex(bytes),
    }
}

fn load_metadata_config() -> Result<MetadataConfig, String> {
    let path = get_config_path()?;
    if !path.exists() {
        return Ok(MetadataConfig::default());
    }

    let content = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let raw: Value = serde_json::from_str(&content).unwrap_or_else(|_| json!({}));
    let Some(meta_val) = raw.get("metadata") else {
        return Ok(MetadataConfig::default());
    };

    let mut cfg: MetadataConfig = serde_json::from_value(meta_val.clone()).unwrap_or_default();
    if cfg.mode != "manual" {
        cfg.mode = "auto".to_string();
    }
    if cfg.selected_source_id.trim().is_empty() {
        cfg.selected_source_id = default_selected_source_id();
    }
    Ok(cfg)
}

fn resolve_all_sources(config: &MetadataConfig) -> Vec<MetadataSourceConfig> {
    let disabled_builtin: HashSet<&str> = config
        .disabled_builtin_ids
        .iter()
        .map(|s| s.as_str())
        .collect();

    let mut list = Vec::new();
    let mut seen_ids = HashSet::new();

    for def in BUILTIN_SOURCES {
        seen_ids.insert(def.id.to_string());
        list.push(MetadataSourceConfig {
            id: def.id.to_string(),
            name: def.name.to_string(),
            base_url: def.base_url.to_string(),
            enabled: !disabled_builtin.contains(def.id),
            builtin: true,
        });
    }

    for custom in &config.custom_sources {
        let id = custom.id.trim().to_string();
        if id.is_empty() || seen_ids.contains(&id) {
            continue;
        }
        let Ok(base_url) = normalize_source_base_url(&custom.base_url) else {
            continue;
        };
        let name = if custom.name.trim().is_empty() {
            base_url.clone()
        } else {
            custom.name.trim().to_string()
        };
        seen_ids.insert(id.clone());
        list.push(MetadataSourceConfig {
            id,
            name,
            base_url,
            enabled: custom.enabled,
            builtin: false,
        });
    }

    list
}

fn load_runtime_state() -> MetadataRuntimeState {
    let Ok(path) = get_runtime_state_path() else {
        return MetadataRuntimeState::default();
    };
    if !path.exists() {
        return MetadataRuntimeState::default();
    }
    fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_runtime_state(state: &MetadataRuntimeState) -> Result<(), String> {
    let path = get_runtime_state_path()?;
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| e.to_string())?;
    write_bytes_atomic(&path, &bytes)
}

fn build_index_from_manifest_and_data(
    manifest: ManifestV2,
    characters_bytes: Option<&[u8]>,
    weapons_bytes: Option<&[u8]>,
) -> MetadataIndex {
    let file_by_path: HashMap<&str, &ManifestFileEntryV2> = manifest
        .files
        .iter()
        .map(|f| (f.path.as_str(), f))
        .collect();

    let mut char6_icons = HashMap::new();
    if let Some(bytes) = characters_bytes {
        if let Ok(records) = serde_json::from_slice::<Vec<CharacterRecord>>(bytes) {
            for rec in records {
                if rec.rarity != 6 {
                    continue;
                }
                let Some(icon_path) = rec
                    .assets
                    .and_then(|a| a.icon)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                if let Some(file_entry) = file_by_path.get(icon_path.as_str()) {
                    char6_icons.insert(
                        rec.id,
                        AssetEntry {
                            rel_path: file_entry.path.clone(),
                            sha256: file_entry.sha256.clone(),
                            size: file_entry.size,
                            mime_type: file_entry.mime_type.clone(),
                        },
                    );
                }
            }
        }
    }

    let mut weapon6_icons = HashMap::new();
    if let Some(bytes) = weapons_bytes {
        if let Ok(records) = serde_json::from_slice::<Vec<WeaponRecord>>(bytes) {
            for rec in records {
                if rec.rarity != 6 {
                    continue;
                }
                let Some(icon_path) = rec
                    .assets
                    .and_then(|a| a.icon)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                if let Some(file_entry) = file_by_path.get(icon_path.as_str()) {
                    weapon6_icons.insert(
                        rec.id,
                        AssetEntry {
                            rel_path: file_entry.path.clone(),
                            sha256: file_entry.sha256.clone(),
                            size: file_entry.size,
                            mime_type: file_entry.mime_type.clone(),
                        },
                    );
                }
            }
        }
    }

    MetadataIndex {
        manifest: Some(manifest),
        char6_icons,
        weapon6_icons,
    }
}

fn load_index_from_disk() -> Result<MetadataIndex, String> {
    let manifest_path = get_local_manifest_path()?;
    if !manifest_path.exists() {
        return Ok(MetadataIndex::default());
    }

    let manifest_text = fs::read_to_string(&manifest_path).map_err(|e| e.to_string())?;
    let manifest: ManifestV2 = match serde_json::from_str::<ManifestV2>(&manifest_text) {
        Ok(m) if m.schema_version == 2 => m,
        _ => return Ok(MetadataIndex::default()),
    };

    let char_bytes = get_core_data_disk_path("characters")
        .ok()
        .and_then(|p| fs::read(p).ok());
    let wpn_bytes = get_core_data_disk_path("weapons")
        .ok()
        .and_then(|p| fs::read(p).ok());

    Ok(build_index_from_manifest_and_data(
        manifest,
        char_bytes.as_deref(),
        wpn_bytes.as_deref(),
    ))
}

fn compute_cache_stats(index: &MetadataIndex) -> CacheStats {
    let mut unique_entries: HashMap<&str, &AssetEntry> = HashMap::new();
    for entry in index.char6_icons.values() {
        unique_entries.insert(entry.rel_path.as_str(), entry);
    }
    for entry in index.weapon6_icons.values() {
        unique_entries.insert(entry.rel_path.as_str(), entry);
    }

    let mut stats = CacheStats {
        cached_count: 0,
        total_count: unique_entries.len(),
        cached_bytes: 0,
        total_bytes: 0,
    };

    for entry in unique_entries.values() {
        stats.total_bytes = stats.total_bytes.saturating_add(entry.size);
        if let Ok(path) = safe_asset_disk_path(&entry.rel_path) {
            if let Ok(meta) = fs::metadata(&path) {
                if meta.is_file() && meta.len() > 0 {
                    stats.cached_count += 1;
                    stats.cached_bytes = stats.cached_bytes.saturating_add(meta.len());
                }
            }
        }
    }

    stats
}

fn build_snapshot(index: &MetadataIndex, config: &MetadataConfig, state: &MetadataRuntimeState) -> MetadataSnapshot {
    let sources = resolve_all_sources(config);
    let cache_stats = compute_cache_stats(index);

    let char_icon_hashes = index
        .char6_icons
        .iter()
        .map(|(id, entry)| (id.clone(), entry.sha256.chars().take(8).collect()))
        .collect();
    let weapon_icon_hashes = index
        .weapon6_icons
        .iter()
        .map(|(id, entry)| (id.clone(), entry.sha256.chars().take(8).collect()))
        .collect();

    let (has_local_manifest, package_version, generated_at, metadata_checksum) = match &index.manifest {
        Some(m) => (
            true,
            m.package_version.clone(),
            m.generated_at.clone(),
            m.metadata_checksum.clone(),
        ),
        None => (false, String::new(), String::new(), String::new()),
    };

    MetadataSnapshot {
        has_local_manifest,
        package_version,
        generated_at,
        metadata_checksum,
        active_source_id: state.active_source_id.clone(),
        active_source_name: state.active_source_name.clone(),
        last_checked_at: state.last_checked_at.clone(),
        last_synced_at: state.last_synced_at.clone(),
        last_error: state.last_error.clone(),
        sources,
        source_probes: state.source_probes.clone(),
        char_icon_hashes,
        weapon_icon_hashes,
        cache_stats,
    }
}

async fn fetch_bytes_once(client: &Client, url: &str, timeout: Duration) -> Result<Vec<u8>, String> {
    let resp = client
        .get(url)
        .timeout(timeout)
        .send()
        .await
        .map_err(|e| format!("请求失败: {}", e))?;

    let status = resp.status();
    if !status.is_success() {
        return Err(format!("HTTP {}", status.as_u16()));
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("读取响应体失败: {}", e))?;

    Ok(bytes.to_vec())
}

async fn fetch_manifest_once(
    client: &Client,
    base_url: &str,
    timeout: Duration,
) -> Result<(ManifestV2, Vec<u8>, u64), String> {
    let manifest_url = format!("{}/manifest.json", base_url.trim_end_matches('/'));
    let started = Instant::now();
    let bytes = fetch_bytes_once(client, &manifest_url, timeout).await?;
    let latency_ms = started.elapsed().as_millis() as u64;

    let manifest: ManifestV2 = serde_json::from_slice(&bytes).map_err(|_| {
        "返回的不是合法的 ManifestV2 JSON（若是 S3/CDN 请填写包含 manifest.json 的根目录，若是 Git 仓库请填写 Raw 根路径）".to_string()
    })?;

    if manifest.schema_version != 2 {
        return Err(format!(
            "不支持的 Manifest 版本: v{}（仅支持 v2）",
            manifest.schema_version
        ));
    }

    Ok((manifest, bytes, latency_ms))
}

struct ProbedManifestWinner {
    source: MetadataSourceConfig,
    manifest: ManifestV2,
    manifest_bytes: Vec<u8>,
    ordered_sources: Vec<MetadataSourceConfig>,
    probes: Vec<SourceProbeResult>,
}

async fn probe_sources_and_pick_winner(
    client: &Client,
    config: &MetadataConfig,
) -> Result<ProbedManifestWinner, String> {
    let all_enabled: Vec<MetadataSourceConfig> = resolve_all_sources(config)
        .into_iter()
        .filter(|s| s.enabled)
        .collect();

    if all_enabled.is_empty() {
        return Err("没有已启用的元数据源，请在设置页启用或添加数据源".to_string());
    }

    if config.mode == "manual" {
        let mut ordered = Vec::with_capacity(all_enabled.len());
        if let Some(selected) = all_enabled
            .iter()
            .find(|s| s.id == config.selected_source_id)
            .cloned()
        {
            ordered.push(selected);
        }
        for s in all_enabled {
            if !ordered.iter().any(|x| x.id == s.id) {
                ordered.push(s);
            }
        }

        let mut probes = Vec::new();
        for (idx, source) in ordered.iter().enumerate() {
            match fetch_manifest_once(client, &source.base_url, Duration::from_secs(PROBE_TIMEOUT_SECS)).await {
                Ok((manifest, manifest_bytes, latency_ms)) => {
                    probes.push(SourceProbeResult {
                        id: source.id.clone(),
                        name: source.name.clone(),
                        base_url: source.base_url.clone(),
                        ok: true,
                        latency_ms: Some(latency_ms),
                        package_version: Some(manifest.package_version.clone()),
                        error: None,
                        checked_at: now_iso(),
                    });
                    let mut final_order = Vec::with_capacity(ordered.len());
                    final_order.push(source.clone());
                    for (j, other) in ordered.iter().enumerate() {
                        if j != idx {
                            final_order.push(other.clone());
                        }
                    }
                    return Ok(ProbedManifestWinner {
                        source: source.clone(),
                        manifest,
                        manifest_bytes,
                        ordered_sources: final_order,
                        probes,
                    });
                }
                Err(err) => {
                    probes.push(SourceProbeResult {
                        id: source.id.clone(),
                        name: source.name.clone(),
                        base_url: source.base_url.clone(),
                        ok: false,
                        latency_ms: None,
                        package_version: None,
                        error: Some(err),
                        checked_at: now_iso(),
                    });
                }
            }
        }

        let summary = probes
            .iter()
            .map(|p| format!("{}: {}", p.name, p.error.as_deref().unwrap_or("未知错误")))
            .collect::<Vec<_>>()
            .join("；");
        return Err(format!("所有元数据源均不可用（{}）", summary));
    }

    // 自动模式：并发竞速探测所有启用源
    let mut join_set = JoinSet::new();
    for source in all_enabled.clone() {
        let client_clone = client.clone();
        join_set.spawn(async move {
            let res = fetch_manifest_once(
                &client_clone,
                &source.base_url,
                Duration::from_secs(PROBE_TIMEOUT_SECS),
            )
            .await;
            (source, res)
        });
    }

    let mut successes: Vec<(MetadataSourceConfig, ManifestV2, Vec<u8>, u64)> = Vec::new();
    let mut probes: Vec<SourceProbeResult> = Vec::new();

    while let Some(joined) = join_set.join_next().await {
        let Ok((source, res)) = joined else {
            continue;
        };
        match res {
            Ok((manifest, bytes, latency_ms)) => {
                probes.push(SourceProbeResult {
                    id: source.id.clone(),
                    name: source.name.clone(),
                    base_url: source.base_url.clone(),
                    ok: true,
                    latency_ms: Some(latency_ms),
                    package_version: Some(manifest.package_version.clone()),
                    error: None,
                    checked_at: now_iso(),
                });
                successes.push((source, manifest, bytes, latency_ms));
            }
            Err(err) => {
                probes.push(SourceProbeResult {
                    id: source.id.clone(),
                    name: source.name.clone(),
                    base_url: source.base_url.clone(),
                    ok: false,
                    latency_ms: None,
                    package_version: None,
                    error: Some(err),
                    checked_at: now_iso(),
                });
            }
        }
    }

    if successes.is_empty() {
        let summary = probes
            .iter()
            .map(|p| format!("{}: {}", p.name, p.error.as_deref().unwrap_or("未知错误")))
            .collect::<Vec<_>>()
            .join("；");
        return Err(format!("所有元数据源探测失败（{}）", summary));
    }

    successes.sort_by_key(|item| item.3);
    let mut ordered_sources: Vec<MetadataSourceConfig> =
        successes.iter().map(|item| item.0.clone()).collect();
    for src in all_enabled {
        if !ordered_sources.iter().any(|x| x.id == src.id) {
            ordered_sources.push(src);
        }
    }

    // 让 probes 保持按配置顺序或延迟升序（成功在前、失败在后）
    probes.sort_by(|a, b| match (a.ok, b.ok) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (true, true) => a.latency_ms.cmp(&b.latency_ms),
        (false, false) => a.name.cmp(&b.name),
    });

    let (winner_source, winner_manifest, winner_bytes, _) = successes.remove(0);

    Ok(ProbedManifestWinner {
        source: winner_source,
        manifest: winner_manifest,
        manifest_bytes: winner_bytes,
        ordered_sources,
        probes,
    })
}

fn find_core_data_entry<'a>(manifest: &'a ManifestV2, module: &str) -> Option<&'a ManifestFileEntryV2> {
    manifest
        .files
        .iter()
        .find(|f| f.scope == "endfield" && f.kind == "data" && f.module == module)
}

fn core_data_needs_update(local_manifest: Option<&ManifestV2>, remote_manifest: &ManifestV2) -> bool {
    let Some(local) = local_manifest else {
        return true;
    };

    if local.package_version != remote_manifest.package_version
        || !local
            .metadata_checksum
            .eq_ignore_ascii_case(&remote_manifest.metadata_checksum)
    {
        return true;
    }

    for module in CORE_DATA_MODULES {
        let Some(remote_entry) = find_core_data_entry(remote_manifest, module) else {
            continue;
        };
        let Ok(disk_path) = get_core_data_disk_path(module) else {
            return true;
        };
        if !disk_path.exists() {
            return true;
        }
        let local_entry = find_core_data_entry(local, module);
        match local_entry {
            Some(le) if le.sha256.eq_ignore_ascii_case(&remote_entry.sha256) => {}
            _ => return true,
        }
    }

    false
}

fn resolve_weapon_pool_type(pool_id: &str) -> &'static str {
    let lower = pool_id.to_ascii_lowercase();
    if lower.contains("constant") {
        "constant"
    } else if lower.starts_with("rerun") || lower.contains("rerun_") {
        "rerun"
    } else {
        "special"
    }
}

fn pick_pool_name(localized: &HashMap<String, String>, fallback_id: &str) -> String {
    for key in ["zh-cn", "zh-tw", "en-us", "ja-jp", "ko-kr"] {
        if let Some(val) = localized.get(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    for val in localized.values() {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    fallback_id.to_string()
}

fn merge_remote_pools_into_array(
    local_array: &mut Vec<Value>,
    char_pools: &[RemotePoolRecord],
    weapon_pools: &[RemotePoolRecord],
) -> (usize, usize) {
    let mut index_by_id: HashMap<(String, String), usize> = HashMap::new();
    for (idx, item) in local_array.iter().enumerate() {
        let pool_id = item
            .get("pool_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let gacha_type = item
            .get("pool_gacha_type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if !pool_id.is_empty() {
            index_by_id.insert((gacha_type, pool_id), idx);
        }
    }

    let mut added = 0usize;
    let mut patched = 0usize;

    let mut apply_batch = |gacha_type: &str, records: &[RemotePoolRecord]| {
        for rec in records {
            let pool_id = rec.id.trim();
            if pool_id.is_empty() {
                continue;
            }
            let up6_id = rec
                .up6_id
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .to_string();

            // 跳过无 UP 的新手/基础常驻角色池
            if gacha_type == "char"
                && up6_id.is_empty()
                && matches!(rec.pool_type.as_str(), "newbie" | "normal")
            {
                continue;
            }

            let pool_name = pick_pool_name(&rec.pool_name, pool_id);
            let pool_type = if gacha_type == "weapon" {
                resolve_weapon_pool_type(pool_id).to_string()
            } else {
                rec.pool_type.trim().to_string()
            };

            let key = (gacha_type.to_string(), pool_id.to_string());
            if let Some(&existing_idx) = index_by_id.get(&key) {
                if let Some(obj) = local_array
                    .get_mut(existing_idx)
                    .and_then(|v| v.as_object_mut())
                {
                    let mut changed = false;

                    let cur_name = obj
                        .get("pool_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    if cur_name.is_empty() && !pool_name.is_empty() {
                        obj.insert("pool_name".to_string(), Value::String(pool_name));
                        changed = true;
                    }

                    let cur_up6_id = obj
                        .get("up6_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    let has_up6_ids = obj
                        .get("up6_ids")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .any(|x| x.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false))
                        })
                        .unwrap_or(false);

                    // 非破坏性原则：绝不覆写已有的 up6_ids / version_num
                    if cur_up6_id.is_empty() && !has_up6_ids && !up6_id.is_empty() {
                        obj.insert("up6_id".to_string(), Value::String(up6_id));
                        changed = true;
                    }

                    let cur_type = obj
                        .get("pool_type")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    if cur_type.is_empty() && !pool_type.is_empty() {
                        obj.insert("pool_type".to_string(), Value::String(pool_type));
                        changed = true;
                    }

                    if changed {
                        patched += 1;
                    }
                }
            } else {
                let mut new_obj = Map::new();
                new_obj.insert(
                    "pool_gacha_type".to_string(),
                    Value::String(gacha_type.to_string()),
                );
                new_obj.insert("pool_id".to_string(), Value::String(pool_id.to_string()));
                new_obj.insert("pool_name".to_string(), Value::String(pool_name));
                new_obj.insert("pool_type".to_string(), Value::String(pool_type));
                new_obj.insert("up6_id".to_string(), Value::String(up6_id));
                index_by_id.insert(key, local_array.len());
                local_array.push(Value::Object(new_obj));
                added += 1;
            }
        }
    };

    apply_batch("char", char_pools);
    apply_batch("weapon", weapon_pools);

    (added, patched)
}

fn merge_pools_into_pool_info(
    char_pools_bytes: Option<&[u8]>,
    weapon_pools_bytes: Option<&[u8]>,
) -> Result<(usize, usize), String> {
    let char_pools: Vec<RemotePoolRecord> = char_pools_bytes
        .and_then(|b| serde_json::from_slice(b).ok())
        .unwrap_or_default();
    let weapon_pools: Vec<RemotePoolRecord> = weapon_pools_bytes
        .and_then(|b| serde_json::from_slice(b).ok())
        .unwrap_or_default();

    if char_pools.is_empty() && weapon_pools.is_empty() {
        return Ok((0, 0));
    }

    let pool_info_path = get_pool_info_path()?;
    let mut local_data = if pool_info_path.exists() {
        let text = fs::read_to_string(&pool_info_path).map_err(|e| e.to_string())?;
        serde_json::from_str::<Value>(&text).unwrap_or_else(|_| default_pool_info())
    } else {
        default_pool_info()
    };

    let Some(local_array) = local_data.as_array_mut() else {
        return Ok((0, 0));
    };

    let (added, patched) = merge_remote_pools_into_array(local_array, &char_pools, &weapon_pools);
    if added > 0 || patched > 0 || !pool_info_path.exists() {
        let bytes = serde_json::to_vec_pretty(&local_data).map_err(|e| e.to_string())?;
        write_bytes_atomic(&pool_info_path, &bytes)?;
    }

    Ok((added, patched))
}

fn collect_files_recursively(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files_recursively(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

async fn refresh_stale_and_prune_cached_images(
    manager: &MetadataManager,
    new_index: &MetadataIndex,
    ordered_sources: &[MetadataSourceConfig],
) -> (usize, usize) {
    let Ok(assets_root) = get_metadata_assets_dir() else {
        return (0, 0);
    };

    let mut expected_by_rel: HashMap<String, AssetEntry> = HashMap::new();
    for entry in new_index.char6_icons.values() {
        expected_by_rel.insert(entry.rel_path.clone(), entry.clone());
    }
    for entry in new_index.weapon6_icons.values() {
        expected_by_rel.insert(entry.rel_path.clone(), entry.clone());
    }

    let mut existing_files = Vec::new();
    collect_files_recursively(&assets_root, &mut existing_files);

    let mut pruned = 0usize;
    let mut stale_entries: Vec<(PathBuf, AssetEntry)> = Vec::new();

    for disk_path in existing_files {
        let Ok(rel) = disk_path.strip_prefix(&assets_root) else {
            continue;
        };
        let rel_str = rel
            .components()
            .filter_map(|c| c.as_os_str().to_str())
            .collect::<Vec<_>>()
            .join("/");

        if rel_str.contains(".tmp.") {
            let _ = fs::remove_file(&disk_path);
            continue;
        }

        match expected_by_rel.get(&rel_str) {
            None => {
                if fs::remove_file(&disk_path).is_ok() {
                    pruned += 1;
                }
            }
            Some(entry) => {
                let is_valid = fs::read(&disk_path)
                    .map(|bytes| sha256_upper_hex(&bytes).eq_ignore_ascii_case(&entry.sha256))
                    .unwrap_or(false);
                if !is_valid {
                    stale_entries.push((disk_path, entry.clone()));
                }
            }
        }
    }

    let mut refreshed = 0usize;
    for (disk_path, entry) in stale_entries {
        match manager
            .download_bytes_with_failover(
                &entry.rel_path,
                Some(&entry.sha256),
                false,
                Some(ordered_sources),
            )
            .await
        {
            Ok(bytes) => {
                if write_bytes_atomic(&disk_path, &bytes).is_ok() {
                    refreshed += 1;
                }
            }
            Err(_) => {
                // 下载刷新失败时移除已过期坏文件，等待下次渲染按需重试
                let _ = fs::remove_file(&disk_path);
            }
        }
    }

    (refreshed, pruned)
}

fn build_http_response(status: StatusCode, content_type: &str, body: Vec<u8>, immutable: bool) -> Response<Vec<u8>> {
    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, OPTIONS");

    if immutable {
        builder = builder.header(header::CACHE_CONTROL, "public, max-age=31536000, immutable");
    } else {
        builder = builder.header(header::CACHE_CONTROL, "no-store");
    }

    builder
        .body(body)
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

pub fn handle_asset_protocol(
    _app: AppHandle,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    if request.method() == Method::OPTIONS {
        responder.respond(build_http_response(
            StatusCode::NO_CONTENT,
            "text/plain",
            Vec::new(),
            false,
        ));
        return;
    }

    let path = request.uri().path().to_string();

    tauri::async_runtime::spawn(async move {
        let manager = MetadataManager::global();
        if let Err(err) = manager.ensure_loaded().await {
            responder.respond(build_http_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "text/plain; charset=utf-8",
                err.into_bytes(),
                false,
            ));
            return;
        }

        let segments: Vec<&str> = path
            .trim_start_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();

        if segments.len() != 2 {
            responder.respond(build_http_response(
                StatusCode::NOT_FOUND,
                "text/plain; charset=utf-8",
                b"not found".to_vec(),
                false,
            ));
            return;
        }

        let (kind, raw_id) = (segments[0], segments[1]);
        let item_id = raw_id.trim_end_matches(".png");

        let entry = {
            let guard = manager.index.read().await;
            match kind {
                "character" => guard.char6_icons.get(item_id).cloned(),
                "weapon" => guard.weapon6_icons.get(item_id).cloned(),
                _ => None,
            }
        };

        let Some(entry) = entry else {
            responder.respond(build_http_response(
                StatusCode::NOT_FOUND,
                "text/plain; charset=utf-8",
                b"asset not indexed".to_vec(),
                false,
            ));
            return;
        };

        match manager.get_or_fetch_asset(&entry).await {
            Ok(bytes) => {
                responder.respond(build_http_response(
                    StatusCode::OK,
                    &entry.mime_type,
                    bytes,
                    true,
                ));
            }
            Err(err) => {
                log::warn!("[metadata] 按需拉取图标失败 ({}): {}", entry.rel_path, err);
                responder.respond(build_http_response(
                    StatusCode::BAD_GATEWAY,
                    "text/plain; charset=utf-8",
                    err.into_bytes(),
                    false,
                ));
            }
        }
    });
}

#[command]
pub async fn metadata_get_snapshot() -> Result<MetadataSnapshot, String> {
    let manager = MetadataManager::global();
    manager.ensure_loaded().await?;
    let config = load_metadata_config()?;
    let state = load_runtime_state();
    let index = manager.index.read().await;
    Ok(build_snapshot(&index, &config, &state))
}

#[command]
pub async fn metadata_check_update() -> Result<CheckUpdateResult, String> {
    let manager = MetadataManager::global();
    manager.ensure_loaded().await?;
    let config = load_metadata_config()?;
    let mut state = load_runtime_state();
    state.last_checked_at = now_iso();

    let client = manager.get_http_client().await?;
    match probe_sources_and_pick_winner(&client, &config).await {
        Ok(winner) => {
            manager.set_fallback_order(winner.ordered_sources.clone()).await;

            let (has_update, is_first_init, local_version) = {
                let index = manager.index.read().await;
                let local_manifest = index.manifest.as_ref();
                let is_first = local_manifest.is_none();
                let local_ver = local_manifest
                    .map(|m| m.package_version.clone())
                    .unwrap_or_default();
                let needs = core_data_needs_update(local_manifest, &winner.manifest);
                (needs, is_first, local_ver)
            };

            state.active_source_id = winner.source.id.clone();
            state.active_source_name = winner.source.name.clone();
            state.last_error.clear();
            state.source_probes = winner.probes.clone();
            let _ = save_runtime_state(&state);

            Ok(CheckUpdateResult {
                has_update,
                is_first_init,
                local_version,
                remote_version: winner.manifest.package_version,
                active_source_id: winner.source.id,
                active_source_name: winner.source.name,
                source_probes: winner.probes,
            })
        }
        Err(err) => {
            state.last_error = err.clone();
            let _ = save_runtime_state(&state);
            Err(err)
        }
    }
}

#[command]
pub async fn metadata_sync_core() -> Result<SyncCoreResult, String> {
    let manager = MetadataManager::global();
    manager.ensure_loaded().await?;
    let config = load_metadata_config()?;
    let mut state = load_runtime_state();
    let now = now_iso();
    state.last_checked_at = now.clone();

    let client = manager.get_http_client().await?;
    let winner = match probe_sources_and_pick_winner(&client, &config).await {
        Ok(w) => w,
        Err(err) => {
            state.last_error = err.clone();
            let _ = save_runtime_state(&state);
            return Err(err);
        }
    };

    manager.set_fallback_order(winner.ordered_sources.clone()).await;

    let local_manifest = {
        let index = manager.index.read().await;
        index.manifest.clone()
    };

    let mut downloaded_any_json = false;
    let mut module_bytes: HashMap<String, Vec<u8>> = HashMap::new();

    for module in CORE_DATA_MODULES {
        let Some(remote_entry) = find_core_data_entry(&winner.manifest, module) else {
            continue;
        };

        let disk_path = get_core_data_disk_path(module)?;
        let local_matches = local_manifest
            .as_ref()
            .and_then(|lm| find_core_data_entry(lm, module))
            .map(|le| le.sha256.eq_ignore_ascii_case(&remote_entry.sha256))
            .unwrap_or(false)
            && disk_path.exists();

        if local_matches {
            if let Ok(bytes) = fs::read(&disk_path) {
                if sha256_lf_normalized(&bytes).eq_ignore_ascii_case(&remote_entry.sha256) {
                    module_bytes.insert((*module).to_string(), bytes);
                    continue;
                }
            }
        }

        let bytes = manager
            .download_bytes_with_failover(
                &remote_entry.path,
                Some(&remote_entry.sha256),
                true,
                Some(&winner.ordered_sources),
            )
            .await?;

        write_bytes_atomic(&disk_path, &bytes)?;
        module_bytes.insert((*module).to_string(), bytes);
        downloaded_any_json = true;
    }

    let manifest_changed = local_manifest
        .as_ref()
        .map(|lm| {
            lm.package_version != winner.manifest.package_version
                || !lm
                    .metadata_checksum
                    .eq_ignore_ascii_case(&winner.manifest.metadata_checksum)
        })
        .unwrap_or(true);

    let local_manifest_path = get_local_manifest_path()?;
    write_bytes_atomic(&local_manifest_path, &winner.manifest_bytes)?;

    let new_index = build_index_from_manifest_and_data(
        winner.manifest.clone(),
        module_bytes.get("characters").map(Vec::as_slice),
        module_bytes.get("weapons").map(Vec::as_slice),
    );

    let (refreshed_images, pruned_images) =
        refresh_stale_and_prune_cached_images(manager, &new_index, &winner.ordered_sources).await;

    let (pool_info_added, pool_info_patched) = merge_pools_into_pool_info(
        module_bytes.get("character_pools").map(Vec::as_slice),
        module_bytes.get("weapon_pools").map(Vec::as_slice),
    )?;

    {
        let mut index_guard = manager.index.write().await;
        *index_guard = new_index.clone();
    }
    {
        let mut flag = manager.index_loaded.write().await;
        *flag = true;
    }

    state.active_source_id = winner.source.id.clone();
    state.active_source_name = winner.source.name.clone();
    state.last_synced_at = now;
    state.last_error.clear();
    state.source_probes = winner.probes;
    save_runtime_state(&state)?;

    let snapshot = build_snapshot(&new_index, &config, &state);
    Ok(SyncCoreResult {
        updated: manifest_changed || downloaded_any_json || refreshed_images > 0 || pruned_images > 0,
        pool_info_updated: pool_info_added > 0 || pool_info_patched > 0,
        pool_info_added,
        pool_info_patched,
        refreshed_images,
        pruned_images,
        snapshot,
    })
}

#[command]
pub async fn metadata_prefetch_icons(app: AppHandle) -> Result<PrefetchResult, String> {
    let manager = MetadataManager::global();
    manager.ensure_loaded().await?;

    let has_manifest = {
        let guard = manager.index.read().await;
        guard.manifest.is_some()
    };
    if !has_manifest {
        metadata_sync_core().await?;
    }

    let entries: Vec<AssetEntry> = {
        let guard = manager.index.read().await;
        let mut unique: HashMap<String, AssetEntry> = HashMap::new();
        for e in guard.char6_icons.values() {
            unique.insert(e.rel_path.clone(), e.clone());
        }
        for e in guard.weapon6_icons.values() {
            unique.insert(e.rel_path.clone(), e.clone());
        }
        unique.into_values().collect()
    };

    let total = entries.len();
    let ordered_sources = manager.get_ordered_sources().await?;
    let semaphore = Arc::new(Semaphore::new(PREFETCH_CONCURRENCY));

    let completed = Arc::new(AtomicU64::new(0));
    let skipped = Arc::new(AtomicU64::new(0));
    let downloaded = Arc::new(AtomicU64::new(0));
    let failed = Arc::new(AtomicU64::new(0));
    let downloaded_bytes = Arc::new(AtomicU64::new(0));

    let _ = app.emit(
        METADATA_PREFETCH_PROGRESS_EVENT,
        PrefetchProgressPayload {
            completed: 0,
            total,
            skipped: 0,
            downloaded: 0,
            failed: 0,
            downloaded_bytes: 0,
        },
    );

    let mut join_set = JoinSet::new();
    for entry in entries {
        let sem = semaphore.clone();
        let sources = ordered_sources.clone();
        let app_clone = app.clone();
        let completed_ref = completed.clone();
        let skipped_ref = skipped.clone();
        let downloaded_ref = downloaded.clone();
        let failed_ref = failed.clone();
        let bytes_ref = downloaded_bytes.clone();

        join_set.spawn(async move {
            let _permit = sem.acquire_owned().await.ok();
            let manager = MetadataManager::global();

            let already_valid = safe_asset_disk_path(&entry.rel_path)
                .ok()
                .and_then(|p| fs::read(p).ok())
                .map(|bytes| sha256_upper_hex(&bytes).eq_ignore_ascii_case(&entry.sha256))
                .unwrap_or(false);

            if already_valid {
                skipped_ref.fetch_add(1, Ordering::Relaxed);
            } else {
                match manager
                    .download_bytes_with_failover(
                        &entry.rel_path,
                        Some(&entry.sha256),
                        false,
                        Some(&sources),
                    )
                    .await
                {
                    Ok(bytes) => {
                        if let Ok(path) = safe_asset_disk_path(&entry.rel_path) {
                            if write_bytes_atomic(&path, &bytes).is_ok() {
                                downloaded_ref.fetch_add(1, Ordering::Relaxed);
                                bytes_ref.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                            } else {
                                failed_ref.fetch_add(1, Ordering::Relaxed);
                            }
                        } else {
                            failed_ref.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Err(_) => {
                        failed_ref.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }

            let done = completed_ref.fetch_add(1, Ordering::Relaxed) + 1;
            let _ = app_clone.emit(
                METADATA_PREFETCH_PROGRESS_EVENT,
                PrefetchProgressPayload {
                    completed: done as usize,
                    total,
                    skipped: skipped_ref.load(Ordering::Relaxed) as usize,
                    downloaded: downloaded_ref.load(Ordering::Relaxed) as usize,
                    failed: failed_ref.load(Ordering::Relaxed) as usize,
                    downloaded_bytes: bytes_ref.load(Ordering::Relaxed),
                },
            );
        });
    }

    while join_set.join_next().await.is_some() {}

    let config = load_metadata_config()?;
    let state = load_runtime_state();
    let index = manager.index.read().await;
    let snapshot = build_snapshot(&index, &config, &state);

    Ok(PrefetchResult {
        total,
        skipped: skipped.load(Ordering::Relaxed) as usize,
        downloaded: downloaded.load(Ordering::Relaxed) as usize,
        failed: failed.load(Ordering::Relaxed) as usize,
        downloaded_bytes: downloaded_bytes.load(Ordering::Relaxed),
        snapshot,
    })
}

#[command]
pub async fn metadata_probe_sources() -> Result<Vec<SourceProbeResult>, String> {
    let manager = MetadataManager::global();
    let config = load_metadata_config()?;
    let all_sources = resolve_all_sources(&config);
    if all_sources.is_empty() {
        return Ok(Vec::new());
    }

    let client = manager.get_http_client().await?;
    let mut join_set = JoinSet::new();
    for source in all_sources {
        let client_clone = client.clone();
        join_set.spawn(async move {
            let res = fetch_manifest_once(
                &client_clone,
                &source.base_url,
                Duration::from_secs(PROBE_TIMEOUT_SECS),
            )
            .await;
            match res {
                Ok((manifest, _, latency_ms)) => SourceProbeResult {
                    id: source.id,
                    name: source.name,
                    base_url: source.base_url,
                    ok: true,
                    latency_ms: Some(latency_ms),
                    package_version: Some(manifest.package_version),
                    error: None,
                    checked_at: now_iso(),
                },
                Err(err) => SourceProbeResult {
                    id: source.id,
                    name: source.name,
                    base_url: source.base_url,
                    ok: false,
                    latency_ms: None,
                    package_version: None,
                    error: Some(err),
                    checked_at: now_iso(),
                },
            }
        });
    }

    let mut probes = Vec::new();
    while let Some(joined) = join_set.join_next().await {
        if let Ok(item) = joined {
            probes.push(item);
        }
    }

    probes.sort_by(|a, b| match (a.ok, b.ok) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (true, true) => a.latency_ms.cmp(&b.latency_ms),
        (false, false) => a.name.cmp(&b.name),
    });

    let mut state = load_runtime_state();
    state.source_probes = probes.clone();
    let _ = save_runtime_state(&state);

    // 同步刷新自动模式的缓存优先顺序
    let enabled_sources = resolve_all_sources(&config);
    let mut ordered = Vec::new();
    for probe in probes.iter().filter(|p| p.ok) {
        if let Some(src) = enabled_sources
            .iter()
            .find(|s| s.id == probe.id && s.enabled)
            .cloned()
        {
            ordered.push(src);
        }
    }
    if !ordered.is_empty() {
        manager.set_fallback_order(ordered).await;
    }

    Ok(probes)
}

#[command]
pub async fn metadata_test_source(base_url: String) -> Result<TestSourceResult, String> {
    let normalized = normalize_source_base_url(&base_url)?;
    let manifest_url = format!("{}/manifest.json", normalized);
    let manager = MetadataManager::global();

    let client = manager.get_http_client().await?;
    match fetch_manifest_once(
        &client,
        &normalized,
        Duration::from_secs(PROBE_TIMEOUT_SECS),
    )
    .await
    {
        Ok((manifest, _, latency_ms)) => Ok(TestSourceResult {
            ok: true,
            normalized_base_url: normalized,
            manifest_url,
            latency_ms: Some(latency_ms),
            package_version: Some(manifest.package_version),
            file_count: Some(manifest.files.len()),
            error: None,
        }),
        Err(err) => Ok(TestSourceResult {
            ok: false,
            normalized_base_url: normalized,
            manifest_url,
            latency_ms: None,
            package_version: None,
            file_count: None,
            error: Some(err),
        }),
    }
}

#[command]
pub async fn metadata_clear_image_cache() -> Result<MetadataSnapshot, String> {
    let assets_dir = get_metadata_assets_dir()?;
    if assets_dir.exists() {
        fs::remove_dir_all(&assets_dir).map_err(|e| e.to_string())?;
    }
    fs::create_dir_all(&assets_dir).map_err(|e| e.to_string())?;

    let manager = MetadataManager::global();
    manager.reload_from_disk().await?;
    let config = load_metadata_config()?;
    let state = load_runtime_state();
    let index = manager.index.read().await;
    Ok(build_snapshot(&index, &config, &state))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_source_base_url_preserves_s3_and_git_raw() {
        assert_eq!(
            normalize_source_base_url("https://s3.example.com/my-bucket/arkenddata/").unwrap(),
            "https://s3.example.com/my-bucket/arkenddata"
        );
        assert_eq!(
            normalize_source_base_url("https://cdn.example.com/manifest.json").unwrap(),
            "https://cdn.example.com"
        );
        assert_eq!(
            normalize_source_base_url("https://git.cat.beer/Bhao/ArkEndData/raw/branch/main/")
                .unwrap(),
            "https://git.cat.beer/Bhao/ArkEndData/raw/branch/main"
        );
        assert_eq!(
            normalize_source_base_url("https://my-bucket.r2.dev").unwrap(),
            "https://my-bucket.r2.dev"
        );
        assert!(normalize_source_base_url("ftp://example.com/data").is_err());
        assert!(normalize_source_base_url("").is_err());
    }

    #[test]
    fn test_lf_normalized_sha256_matches_crlf_and_lf() {
        let lf = b"{\"a\":1}\n{\"b\":2}\n";
        let crlf = b"{\"a\":1}\r\n{\"b\":2}\r\n";
        assert_eq!(sha256_lf_normalized(lf), sha256_lf_normalized(crlf));
    }

    #[test]
    fn test_non_destructive_pool_merge() {
        let mut local = vec![
            json!({
                "pool_gacha_type": "char",
                "pool_id": "joint_1_2_2",
                "pool_name": "辉光庆典",
                "pool_type": "extra",
                "up6_id": "",
                "up6_ids": ["chr_0016_laevat", "chr_0013_aglina", "chr_0025_ardelia", "chr_0029_pograni"]
            }),
            json!({
                "pool_gacha_type": "char",
                "pool_id": "rerun_chr_yvonne",
                "pool_name": "绚丽异彩",
                "pool_type": "rerun",
                "up6_id": "chr_0017_yvonne",
                "version_num": "1"
            }),
            json!({
                "pool_gacha_type": "weapon",
                "pool_id": "weponbox_1_0_1",
                "pool_name": "",
                "pool_type": "special",
                "up6_id": ""
            }),
        ];

        let char_pools = vec![
            RemotePoolRecord {
                id: "beginner".to_string(),
                pool_type: "newbie".to_string(),
                pool_name: HashMap::from([("zh-cn".to_string(), "启程寻访".to_string())]),
                up6_id: None,
            },
            RemotePoolRecord {
                id: "joint_1_2_2".to_string(),
                pool_type: "extra".to_string(),
                pool_name: HashMap::from([("zh-cn".to_string(), "辉光庆典".to_string())]),
                up6_id: Some("chr_0016_laevat".to_string()),
            },
            RemotePoolRecord {
                id: "rerun_chr_yvonne".to_string(),
                pool_type: "rerun".to_string(),
                pool_name: HashMap::from([("zh-cn".to_string(), "绚丽异彩".to_string())]),
                up6_id: Some("chr_0017_yvonne".to_string()),
            },
            RemotePoolRecord {
                id: "special_1_7_1".to_string(),
                pool_type: "special".to_string(),
                pool_name: HashMap::from([("zh-cn".to_string(), "锻砧、行囊与蜜糖".to_string())]),
                up6_id: Some("chr_0040_sweetpie".to_string()),
            },
        ];

        let weapon_pools = vec![
            RemotePoolRecord {
                id: "weponbox_1_0_1".to_string(),
                pool_type: "special".to_string(),
                pool_name: HashMap::from([("zh-cn".to_string(), "熔铸申领".to_string())]),
                up6_id: Some("wpn_sword_0006".to_string()),
            },
            RemotePoolRecord {
                id: "weaponbox_constant_3".to_string(),
                pool_type: "constant".to_string(),
                pool_name: HashMap::from([("zh-cn".to_string(), "远途申领".to_string())]),
                up6_id: Some("wpn_sword_0016".to_string()),
            },
        ];

        let (added, patched) = merge_remote_pools_into_array(&mut local, &char_pools, &weapon_pools);
        assert_eq!(added, 2);
        assert_eq!(patched, 1);

        // joint_1_2_2 保留 4 个 up6_ids 且不写入单 up6_id
        assert_eq!(local[0]["up6_ids"].as_array().unwrap().len(), 4);
        assert_eq!(local[0]["up6_id"], "");

        // rerun_chr_yvonne 保留 version_num
        assert_eq!(local[1]["version_num"], "1");

        // weponbox_1_0_1 补齐空字段
        assert_eq!(local[2]["pool_name"], "熔铸申领");
        assert_eq!(local[2]["up6_id"], "wpn_sword_0006");

        // 新池入库且跳过 beginner
        assert!(local.iter().any(|x| x["pool_id"] == "special_1_7_1"));
        assert!(local.iter().any(|x| x["pool_id"] == "weaponbox_constant_3" && x["pool_type"] == "constant"));
        assert!(!local.iter().any(|x| x["pool_id"] == "beginner"));
    }

    #[test]
    fn test_safe_asset_path_rejects_traversal() {
        assert!(safe_asset_disk_path("../evil.png").is_err());
        assert!(safe_asset_disk_path("/etc/passwd").is_err());
        assert!(safe_asset_disk_path("endfield/images/character/icon/chr_0016_laevat.png").is_ok());
    }

    #[tokio::test]
    #[ignore = "live network integration test against ArkEndData"]
    async fn test_live_arkenddata_end_to_end() {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(DOWNLOAD_TIMEOUT_SECS))
            .build()
            .unwrap();
        let base_url = BUILTIN_SOURCES[0].base_url;

        let (manifest, _, latency_ms) =
            fetch_manifest_once(&client, base_url, Duration::from_secs(PROBE_TIMEOUT_SECS))
                .await
                .expect("manifest fetch failed");
        assert_eq!(manifest.schema_version, 2);
        println!(
            "manifest v{} ok in {}ms, files={}",
            manifest.package_version,
            latency_ms,
            manifest.files.len()
        );

        let mut module_bytes: HashMap<&str, Vec<u8>> = HashMap::new();
        for module in CORE_DATA_MODULES {
            let entry = find_core_data_entry(&manifest, module).expect("core module missing");
            let url = format!("{}/{}", base_url, entry.path);
            let bytes = fetch_bytes_once(&client, &url, Duration::from_secs(DOWNLOAD_TIMEOUT_SECS))
                .await
                .expect("core json download failed");
            let actual_hash = sha256_lf_normalized(&bytes);
            assert!(
                actual_hash.eq_ignore_ascii_case(&entry.sha256),
                "hash mismatch for {}",
                module
            );
            module_bytes.insert(*module, bytes);
        }

        let index = build_index_from_manifest_and_data(
            manifest.clone(),
            module_bytes.get("characters").map(Vec::as_slice),
            module_bytes.get("weapons").map(Vec::as_slice),
        );
        assert!(!index.char6_icons.is_empty());
        assert!(!index.weapon6_icons.is_empty());
        println!(
            "indexed char6={}, weapon6={}",
            index.char6_icons.len(),
            index.weapon6_icons.len()
        );

        // 抽样校验 1 张干员图 + 1 张武器图 SHA-256
        let sample_char = index.char6_icons.values().next().unwrap();
        let char_png = fetch_bytes_once(
            &client,
            &format!("{}/{}", base_url, sample_char.rel_path),
            Duration::from_secs(DOWNLOAD_TIMEOUT_SECS),
        )
        .await
        .expect("char png fetch failed");
        assert!(sha256_upper_hex(&char_png).eq_ignore_ascii_case(&sample_char.sha256));

        let sample_wpn = index.weapon6_icons.values().next().unwrap();
        let wpn_png = fetch_bytes_once(
            &client,
            &format!("{}/{}", base_url, sample_wpn.rel_path),
            Duration::from_secs(DOWNLOAD_TIMEOUT_SECS),
        )
        .await
        .expect("weapon png fetch failed");
        assert!(sha256_upper_hex(&wpn_png).eq_ignore_ascii_case(&sample_wpn.sha256));

        // 验证卡池非破坏性合并真实数据
        let mut pools_arr = default_pool_info().as_array().cloned().unwrap();
        let char_pools: Vec<RemotePoolRecord> =
            serde_json::from_slice(module_bytes.get("character_pools").unwrap()).unwrap();
        let weapon_pools: Vec<RemotePoolRecord> =
            serde_json::from_slice(module_bytes.get("weapon_pools").unwrap()).unwrap();
        let (added, patched) =
            merge_remote_pools_into_array(&mut pools_arr, &char_pools, &weapon_pools);
        println!("pool merge: added={}, patched={}, total={}", added, patched, pools_arr.len());
        assert!(added > 0);
        // joint_1_2_2 必须仍保留 4 个 up6_ids
        let joint = pools_arr
            .iter()
            .find(|x| x["pool_id"] == "joint_1_2_2")
            .expect("joint_1_2_2 missing");
        assert_eq!(joint["up6_ids"].as_array().unwrap().len(), 4);
    }
}
