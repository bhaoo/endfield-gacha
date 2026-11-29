use crate::get_config_path;
use reqwest::{Client, Proxy, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::time::{Duration, Instant};
use tauri::command;

const DEFAULT_TEST_URL: &str =
    "https://raw.githubusercontent.com/bhaoo/ArkMetaData/refs/heads/main/manifest.json";
const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/bhaoo/endfield-gacha/releases/latest";
const UPDATE_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/125.0.6422.112 Safari/537.36";

fn default_true() -> bool {
    true
}

fn default_proxy_mode() -> String {
    "system".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyModule {
    Metadata,
    Update,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProxyModulesConfig {
    #[serde(default = "default_true")]
    pub metadata: bool,
    #[serde(default = "default_true")]
    pub update: bool,
}

impl Default for ProxyModulesConfig {
    fn default() -> Self {
        Self {
            metadata: true,
            update: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProxyConfig {
    /// "system" | "custom" | "direct"
    #[serde(default = "default_proxy_mode")]
    pub mode: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub modules: ProxyModulesConfig,
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            mode: default_proxy_mode(),
            url: String::new(),
            modules: ProxyModulesConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyTestResult {
    pub ok: bool,
    pub mode: String,
    pub target_url: String,
    pub status_code: Option<u16>,
    pub latency_ms: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitHubReleaseInfo {
    pub tag_name: String,
    pub html_url: String,
}

pub fn normalize_proxy_url(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("代理地址不能为空".to_string());
    }

    let parsed = Url::parse(trimmed).map_err(|e| format!("无效的代理地址格式: {}", e))?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https" | "socks5" | "socks5h") {
        return Err(format!(
            "不支持的代理协议「{}」，仅支持 http://、https://、socks5://、socks5h://",
            scheme
        ));
    }

    if parsed.host_str().is_none() {
        return Err("代理地址缺少有效主机名".to_string());
    }

    Ok(trimmed.to_string())
}

pub fn load_proxy_config() -> Result<ProxyConfig, String> {
    let path = get_config_path()?;
    if !path.exists() {
        return Ok(ProxyConfig::default());
    }

    let content = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let raw: Value = serde_json::from_str(&content).unwrap_or_else(|_| json!({}));
    let Some(proxy_val) = raw.get("proxy") else {
        return Ok(ProxyConfig::default());
    };

    let mut cfg: ProxyConfig = serde_json::from_value(proxy_val.clone()).unwrap_or_default();
    if !matches!(cfg.mode.as_str(), "system" | "custom" | "direct") {
        cfg.mode = default_proxy_mode();
    }
    cfg.url = cfg.url.trim().to_string();
    Ok(cfg)
}

pub fn effective_mode_for_module(cfg: &ProxyConfig, module: ProxyModule) -> (&'static str, String) {
    let enabled_for_module = match module {
        ProxyModule::Metadata => cfg.modules.metadata,
        ProxyModule::Update => cfg.modules.update,
    };

    if !enabled_for_module {
        return ("system", String::new());
    }

    match cfg.mode.as_str() {
        "direct" => ("direct", String::new()),
        "custom" => ("custom", cfg.url.trim().to_string()),
        _ => ("system", String::new()),
    }
}

pub fn proxy_fingerprint_for_module(cfg: &ProxyConfig, module: ProxyModule) -> String {
    let (mode, url) = effective_mode_for_module(cfg, module);
    format!("{}|{}", mode, url)
}

pub fn build_client_with_proxy(
    user_agent: &str,
    timeout: Duration,
    mode: &str,
    proxy_url: &str,
) -> Result<Client, String> {
    let mut builder = Client::builder().user_agent(user_agent).timeout(timeout);

    match mode {
        "direct" => {
            builder = builder.no_proxy();
        }
        "custom" => {
            let normalized = normalize_proxy_url(proxy_url)?;
            let proxy =
                Proxy::all(&normalized).map_err(|e| format!("初始化代理失败: {}", e))?;
            builder = builder.no_proxy().proxy(proxy);
        }
        _ => {
            // "system": 遵循 reqwest 默认系统代理/环境变量代理
        }
    }

    builder
        .build()
        .map_err(|e| format!("创建 HTTP 客户端失败: {}", e))
}

pub fn build_http_client_for_module(
    user_agent: &str,
    timeout: Duration,
    module: ProxyModule,
) -> Result<(Client, String), String> {
    let cfg = load_proxy_config().unwrap_or_default();
    let (mode, url) = effective_mode_for_module(&cfg, module);
    let fingerprint = format!("{}|{}", mode, url);
    let client = build_client_with_proxy(user_agent, timeout, mode, &url)?;
    Ok((client, fingerprint))
}

#[command]
pub async fn proxy_test_connection(
    override_config: Option<ProxyConfig>,
    target_url: Option<String>,
) -> Result<ProxyTestResult, String> {
    let cfg = match override_config {
        Some(c) => c,
        None => load_proxy_config()?,
    };
    let mode = match cfg.mode.as_str() {
        "custom" => "custom",
        "direct" => "direct",
        _ => "system",
    };

    let url = target_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_TEST_URL)
        .to_string();

    let client = match build_client_with_proxy(
        UPDATE_USER_AGENT,
        Duration::from_secs(10),
        mode,
        &cfg.url,
    ) {
        Ok(c) => c,
        Err(err) => {
            return Ok(ProxyTestResult {
                ok: false,
                mode: mode.to_string(),
                target_url: url,
                status_code: None,
                latency_ms: None,
                error: Some(err),
            });
        }
    };

    let started = Instant::now();
    match client.get(&url).send().await {
        Ok(resp) => {
            let status = resp.status();
            let latency_ms = started.elapsed().as_millis() as u64;
            if status.is_success() {
                Ok(ProxyTestResult {
                    ok: true,
                    mode: mode.to_string(),
                    target_url: url,
                    status_code: Some(status.as_u16()),
                    latency_ms: Some(latency_ms),
                    error: None,
                })
            } else {
                Ok(ProxyTestResult {
                    ok: false,
                    mode: mode.to_string(),
                    target_url: url,
                    status_code: Some(status.as_u16()),
                    latency_ms: Some(latency_ms),
                    error: Some(format!("远端返回 HTTP {}", status.as_u16())),
                })
            }
        }
        Err(err) => Ok(ProxyTestResult {
            ok: false,
            mode: mode.to_string(),
            target_url: url,
            status_code: None,
            latency_ms: None,
            error: Some(format!("连接失败: {}", err)),
        }),
    }
}

#[command]
pub async fn fetch_latest_github_release() -> Result<GitHubReleaseInfo, String> {
    let (client, _) = build_http_client_for_module(
        UPDATE_USER_AGENT,
        Duration::from_secs(12),
        ProxyModule::Update,
    )?;

    let resp = client
        .get(GITHUB_LATEST_RELEASE_URL)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("请求失败: {}", e))?;

    let status = resp.status();
    if !status.is_success() {
        return Err(format!("请求失败: {}", status.as_u16()));
    }

    resp.json::<GitHubReleaseInfo>()
        .await
        .map_err(|e| format!("解析发行版信息失败: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_proxy_url() {
        assert_eq!(
            normalize_proxy_url("http://127.0.0.1:7890").unwrap(),
            "http://127.0.0.1:7890"
        );
        assert_eq!(
            normalize_proxy_url("socks5://user:pass@127.0.0.1:1080").unwrap(),
            "socks5://user:pass@127.0.0.1:1080"
        );
        assert_eq!(
            normalize_proxy_url("socks5h://127.0.0.1:7891").unwrap(),
            "socks5h://127.0.0.1:7891"
        );
        assert!(normalize_proxy_url("127.0.0.1:7890").is_err());
        assert!(normalize_proxy_url("ftp://127.0.0.1:21").is_err());
        assert!(normalize_proxy_url("").is_err());
    }

    #[test]
    fn test_effective_mode_respects_module_flags() {
        let cfg = ProxyConfig {
            mode: "custom".to_string(),
            url: "http://127.0.0.1:7890".to_string(),
            modules: ProxyModulesConfig {
                metadata: true,
                update: false,
            },
        };
        assert_eq!(
            effective_mode_for_module(&cfg, ProxyModule::Metadata),
            ("custom", "http://127.0.0.1:7890".to_string())
        );
        assert_eq!(
            effective_mode_for_module(&cfg, ProxyModule::Update),
            ("system", String::new())
        );
    }

    #[test]
    fn test_build_client_supports_socks5_and_direct() {
        assert!(build_client_with_proxy(
            "test",
            Duration::from_secs(5),
            "socks5",
            ""
        )
        .is_ok());
        assert!(build_client_with_proxy(
            "test",
            Duration::from_secs(5),
            "custom",
            "socks5://127.0.0.1:7890"
        )
        .is_ok());
        assert!(build_client_with_proxy("test", Duration::from_secs(5), "direct", "").is_ok());
    }
}
