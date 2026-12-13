//! Luna Shields: native network ad/tracker blocking, cosmetic filtering,
//! cookie isolation, consent-banner suppression, HTTPS upgrades, and per-profile config.

use super::{Result, preferences};
use adblock::{
    Engine,
    lists::{FilterSet, ParseOptions},
    request::Request as AdblockRequest,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::c_void,
    fs,
    io::Read,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::{LPARAM, WPARAM},
        Networking::WinHttp::*,
        System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::PostThreadMessageW,
    },
    core::PCWSTR,
};

pub const CONFIG_FILE: &str = "shields_config.json";
const MAX_CONFIG_BYTES: u64 = 256 * 1024;
const MAX_LIST_BYTES: usize = 12 * 1024 * 1024;
const UPDATE_INTERVAL_SECS: u64 = 24 * 3600;
const DAT_FORMAT_VERSION: u32 = 1;
pub const MAX_BLOCKED_LOG: usize = 200;

const EASYLIST_BUILTIN: &str = include_str!("../assets/shields/easylist.txt");
const EASYPRIVACY_BUILTIN: &str = include_str!("../assets/shields/easyprivacy.txt");
const EASYLIST_COOKIE_BUILTIN: &str = include_str!("../assets/shields/easylist-cookie.txt");

const FILTER_SOURCES: [(&str, &str, &str); 3] = [
    (
        "easylist",
        "easylist.txt",
        "https://easylist.to/easylist/easylist.txt",
    ),
    (
        "easyprivacy",
        "easyprivacy.txt",
        "https://easylist.to/easylist/easyprivacy.txt",
    ),
    (
        "easylist-cookie",
        "easylist-cookie.txt",
        "https://secure.fanboy.co.nz/fanboy-cookiemonster.txt",
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AdBlockLevel {
    #[default]
    Standard,
    Aggressive,
    Disabled,
}

impl AdBlockLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Aggressive => "aggressive",
            Self::Disabled => "disabled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "standard" => Some(Self::Standard),
            "aggressive" => Some(Self::Aggressive),
            "disabled" => Some(Self::Disabled),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CookiePolicy {
    #[default]
    BlockCrossSite,
    BlockAll,
    AllowAll,
}

impl CookiePolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BlockCrossSite => "block_cross_site",
            Self::BlockAll => "block_all",
            Self::AllowAll => "allow_all",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "block_cross_site" => Some(Self::BlockCrossSite),
            "block_all" => Some(Self::BlockAll),
            "allow_all" => Some(Self::AllowAll),
            _ => None,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalDefaults {
    #[serde(default)]
    pub ad_block: AdBlockLevel,
    #[serde(default)]
    pub cookie_policy: CookiePolicy,
    #[serde(default = "default_true")]
    pub block_cookie_notices: bool,
    #[serde(default = "default_true")]
    pub https_upgrade: bool,
}

impl Default for GlobalDefaults {
    fn default() -> Self {
        Self {
            ad_block: AdBlockLevel::Standard,
            cookie_policy: CookiePolicy::BlockCrossSite,
            block_cookie_notices: true,
            https_upgrade: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteOverride {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ad_block: Option<AdBlockLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cookie_policy: Option<CookiePolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_cookie_notices: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub https_upgrade: Option<bool>,
}

impl Default for SiteOverride {
    fn default() -> Self {
        Self {
            enabled: true,
            ad_block: None,
            cookie_policy: None,
            block_cookie_notices: None,
            https_upgrade: None,
        }
    }
}

impl SiteOverride {
    fn is_redundant(&self) -> bool {
        self.enabled
            && self.ad_block.is_none()
            && self.cookie_policy.is_none()
            && self.block_cookie_notices.is_none()
            && self.https_upgrade.is_none()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShieldsConfig {
    #[serde(default)]
    pub global_defaults: GlobalDefaults,
    #[serde(default)]
    pub site_overrides: BTreeMap<String, SiteOverride>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EffectiveShields {
    pub host: String,
    pub enabled: bool,
    pub ad_block: AdBlockLevel,
    pub cookie_policy: CookiePolicy,
    pub block_cookie_notices: bool,
    pub https_upgrade: bool,
}

impl ShieldsConfig {
    pub fn resolve(&self, host: &str) -> EffectiveShields {
        let host_norm = normalize_host(host).unwrap_or_default();
        let ov = (!host_norm.is_empty())
            .then(|| self.site_overrides.get(&host_norm))
            .flatten();
        let enabled = ov.is_none_or(|o| o.enabled);
        if !enabled {
            return EffectiveShields {
                host: host_norm,
                enabled: false,
                ad_block: AdBlockLevel::Disabled,
                cookie_policy: CookiePolicy::AllowAll,
                block_cookie_notices: false,
                https_upgrade: false,
            };
        }
        EffectiveShields {
            host: host_norm,
            enabled: true,
            ad_block: ov
                .and_then(|o| o.ad_block)
                .unwrap_or(self.global_defaults.ad_block),
            cookie_policy: ov
                .and_then(|o| o.cookie_policy)
                .unwrap_or(self.global_defaults.cookie_policy),
            block_cookie_notices: ov
                .and_then(|o| o.block_cookie_notices)
                .unwrap_or(self.global_defaults.block_cookie_notices),
            https_upgrade: ov
                .and_then(|o| o.https_upgrade)
                .unwrap_or(self.global_defaults.https_upgrade),
        }
    }
}

pub struct ShieldsConfigStore {
    pub config: ShieldsConfig,
    /// `Some(profile_dir)` for persistent profiles, `None` for InPrivate (memory-only overrides).
    profile_dir: Option<PathBuf>,
}

impl ShieldsConfigStore {
    pub fn load_persistent(profile_dir: PathBuf) -> Result<Self> {
        let path = profile_dir.join(CONFIG_FILE);
        let config = read_config_file(&path)?.unwrap_or_default();
        if !path.exists() {
            let _ = preferences::save_json(&profile_dir, CONFIG_FILE, &config);
        }
        Ok(Self {
            config,
            profile_dir: Some(profile_dir),
        })
    }

    pub fn load_private(inherited_defaults: GlobalDefaults) -> Self {
        Self {
            config: ShieldsConfig {
                global_defaults: inherited_defaults,
                site_overrides: BTreeMap::new(),
            },
            profile_dir: None,
        }
    }

    pub fn resolve_url(&self, url: &str) -> EffectiveShields {
        let host = host_from_url(url).unwrap_or_default();
        self.config.resolve(&host)
    }

    pub fn set_site_enabled(&mut self, host: &str, enabled: bool) -> Result<()> {
        let Some(host) = normalize_host(host) else {
            return Err("No active site host".into());
        };
        let entry = self.config.site_overrides.entry(host.clone()).or_default();
        entry.enabled = enabled;
        if entry.is_redundant() {
            self.config.site_overrides.remove(&host);
        }
        self.save()
    }

    pub fn set_site_ad_block(&mut self, host: &str, level: AdBlockLevel) -> Result<()> {
        let Some(host) = normalize_host(host) else {
            return Err("No active site host".into());
        };
        let default = self.config.global_defaults.ad_block;
        let entry = self.config.site_overrides.entry(host.clone()).or_default();
        entry.ad_block = if level == default { None } else { Some(level) };
        if entry.is_redundant() {
            self.config.site_overrides.remove(&host);
        }
        self.save()
    }

    pub fn set_site_cookie_policy(&mut self, host: &str, policy: CookiePolicy) -> Result<()> {
        let Some(host) = normalize_host(host) else {
            return Err("No active site host".into());
        };
        let default = self.config.global_defaults.cookie_policy;
        let entry = self.config.site_overrides.entry(host.clone()).or_default();
        entry.cookie_policy = if policy == default {
            None
        } else {
            Some(policy)
        };
        if entry.is_redundant() {
            self.config.site_overrides.remove(&host);
        }
        self.save()
    }

    pub fn set_site_cookie_notices(&mut self, host: &str, block: bool) -> Result<()> {
        let Some(host) = normalize_host(host) else {
            return Err("No active site host".into());
        };
        let default = self.config.global_defaults.block_cookie_notices;
        let entry = self.config.site_overrides.entry(host.clone()).or_default();
        entry.block_cookie_notices = if block == default { None } else { Some(block) };
        if entry.is_redundant() {
            self.config.site_overrides.remove(&host);
        }
        self.save()
    }

    pub fn set_site_https_upgrade(&mut self, host: &str, upgrade: bool) -> Result<()> {
        let Some(host) = normalize_host(host) else {
            return Err("No active site host".into());
        };
        let default = self.config.global_defaults.https_upgrade;
        let entry = self.config.site_overrides.entry(host.clone()).or_default();
        entry.https_upgrade = if upgrade == default {
            None
        } else {
            Some(upgrade)
        };
        if entry.is_redundant() {
            self.config.site_overrides.remove(&host);
        }
        self.save()
    }

    pub fn update_global_defaults(&mut self, defaults: GlobalDefaults) -> Result<()> {
        self.config.global_defaults = defaults;
        self.save()
    }

    fn save(&self) -> Result<()> {
        if let Some(dir) = &self.profile_dir {
            preferences::save_json(dir, CONFIG_FILE, &self.config)?;
        }
        Ok(())
    }
}

pub fn load_global_defaults_from_dir(profile_dir: &Path) -> GlobalDefaults {
    read_config_file(&profile_dir.join(CONFIG_FILE))
        .ok()
        .flatten()
        .map(|c| c.global_defaults)
        .unwrap_or_default()
}

fn read_config_file(path: &Path) -> Result<Option<ShieldsConfig>> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_CONFIG_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Ok(None);
    }
    Ok(serde_json::from_slice(&bytes).ok())
}

pub fn normalize_host(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains("://") {
        return host_from_url(trimmed);
    }
    let host = trimmed
        .trim_end_matches('.')
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    (!host.is_empty() && !host.contains('/') && !host.contains(' ')).then_some(host)
}

pub fn host_from_url(raw: &str) -> Option<String> {
    let url = url::Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?;
    normalize_host(host)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockedCategory {
    AdOrTracker,
    CookieNotice,
}

#[derive(Clone, Debug, Serialize)]
pub struct BlockedItem {
    pub url: String,
    pub host: String,
    pub resource_type: String,
    pub category: BlockedCategory,
}

#[derive(Clone, Debug, Default)]
pub struct TabShieldState {
    pub current_page_url: String,
    pub blocked_items: Vec<BlockedItem>,
    pub total_blocked: usize,
    pub pending_https_upgrade: Option<PendingHttpsUpgrade>,
}

#[derive(Clone, Debug)]
pub struct PendingHttpsUpgrade {
    pub original_http: String,
    pub upgraded_https: String,
    pub host: String,
}

impl TabShieldState {
    pub fn reset_for_navigation(&mut self, page_url: &str) {
        self.current_page_url = page_url.to_owned();
        self.blocked_items.clear();
        self.total_blocked = 0;
    }

    pub fn record_block(&mut self, url: String, resource_type: &str, category: BlockedCategory) {
        self.total_blocked = self.total_blocked.saturating_add(1);
        if self.blocked_items.len() < MAX_BLOCKED_LOG {
            let host = host_from_url(&url).unwrap_or_else(|| url.clone());
            self.blocked_items.push(BlockedItem {
                url,
                host,
                resource_type: resource_type.to_owned(),
                category,
            });
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestDecision {
    pub block: Option<BlockedCategory>,
    pub strip_cookie_header: bool,
    pub strip_set_cookie: bool,
    pub is_third_party: bool,
}

pub struct CosmeticPayload {
    ads: Option<adblock::cosmetic_filter_cache::UrlSpecificResources>,
    consent: Option<adblock::cosmetic_filter_cache::UrlSpecificResources>,
}

impl CosmeticPayload {
    pub fn needs_document_tokens(&self) -> bool {
        [&self.ads, &self.consent]
            .into_iter()
            .flatten()
            .any(|rules| !rules.generichide)
    }
}

pub struct ShieldsEngine {
    ads_trackers: Engine,
    cookie_notices: Engine,
}

impl ShieldsEngine {
    #[cfg(test)]
    pub fn from_builtin() -> Self {
        Self::compile_from_texts(
            EASYLIST_BUILTIN,
            EASYPRIVACY_BUILTIN,
            EASYLIST_COOKIE_BUILTIN,
        )
    }

    pub fn compile_from_texts(easylist: &str, easyprivacy: &str, easylist_cookie: &str) -> Self {
        let mut ads_set = FilterSet::new(false);
        ads_set.add_filter_list(easylist.to_owned(), ParseOptions::default());
        ads_set.add_filter_list(easyprivacy.to_owned(), ParseOptions::default());
        let ads_trackers = Engine::new_with_filter_set(ads_set);

        let mut cookie_set = FilterSet::new(false);
        cookie_set.add_filter_list(easylist_cookie.to_owned(), ParseOptions::default());
        let cookie_notices = Engine::new_with_filter_set(cookie_set);

        Self {
            ads_trackers,
            cookie_notices,
        }
    }

    pub fn load_or_initialize(root_dir: &Path) -> Arc<Self> {
        let dir = filter_lists_dir(root_dir);
        let _ = fs::create_dir_all(&dir);
        let ads_dat = dir.join("ads_trackers.dat");
        let cookie_dat = dir.join("cookie_notices.dat");
        let meta = read_meta(&dir);

        if meta
            .as_ref()
            .is_some_and(|m| m.format_version == DAT_FORMAT_VERSION)
            && let (Ok(ads_bytes), Ok(cookie_bytes)) = (fs::read(&ads_dat), fs::read(&cookie_dat))
        {
            let mut ads_engine = Engine::default();
            let mut cookie_engine = Engine::default();
            if ads_engine.deserialize(&ads_bytes).is_ok()
                && cookie_engine.deserialize(&cookie_bytes).is_ok()
            {
                return Arc::new(Self {
                    ads_trackers: ads_engine,
                    cookie_notices: cookie_engine,
                });
            }
        }

        let easylist = ensure_list_text(&dir, "easylist.txt", EASYLIST_BUILTIN);
        let easyprivacy = ensure_list_text(&dir, "easyprivacy.txt", EASYPRIVACY_BUILTIN);
        let cookie = ensure_list_text(&dir, "easylist-cookie.txt", EASYLIST_COOKIE_BUILTIN);
        let engine = Self::compile_from_texts(&easylist, &easyprivacy, &cookie);
        let meta = meta
            .filter(|m| m.format_version == DAT_FORMAT_VERSION)
            .unwrap_or_else(|| FilterMeta {
                format_version: DAT_FORMAT_VERSION,
                last_updated_unix_s: 0,
                etags: HashMap::new(),
                last_modified: HashMap::new(),
            });
        if write_dat_cache(&dir, &engine).is_ok() {
            let _ = preferences::save_json(&dir, "meta.json", &meta);
        }
        Arc::new(engine)
    }

    pub fn spawn_background_update(
        root_dir: PathBuf,
        notify_msg: u32,
        tx: mpsc::Sender<Arc<ShieldsEngine>>,
    ) {
        let dir = filter_lists_dir(&root_dir);
        let thread_id = unsafe { GetCurrentThreadId() };
        std::thread::spawn(move || {
            loop {
                let wait = read_meta(&dir).map_or(0, |meta| {
                    UPDATE_INTERVAL_SECS
                        .saturating_sub(unix_now_secs().saturating_sub(meta.last_updated_unix_s))
                });
                std::thread::sleep(Duration::from_secs(wait));
                if let Some(updated) = try_update_lists(&dir) {
                    if tx.send(updated).is_err() {
                        break;
                    }
                    let _ =
                        unsafe { PostThreadMessageW(thread_id, notify_msg, WPARAM(0), LPARAM(0)) };
                }
                std::thread::sleep(Duration::from_secs(3600));
            }
        });
    }

    pub fn evaluate_request(
        &self,
        effective: &EffectiveShields,
        request_url: &str,
        source_url: &str,
        resource_type: &str,
        method: &str,
    ) -> RequestDecision {
        let effective_source = if source_url.is_empty() || resource_type == "document" {
            request_url
        } else {
            source_url
        };
        let Ok(req) = AdblockRequest::new(request_url, effective_source, resource_type, method)
        else {
            return RequestDecision {
                block: None,
                strip_cookie_header: effective.cookie_policy == CookiePolicy::BlockAll,
                strip_set_cookie: effective.cookie_policy == CookiePolicy::BlockAll,
                is_third_party: false,
            };
        };

        let is_third_party = req.is_third_party;
        let strip_cookie_header = match effective.cookie_policy {
            CookiePolicy::BlockAll => true,
            CookiePolicy::BlockCrossSite => {
                resource_type != "document"
                    && (is_third_party || http_scheme(request_url) != http_scheme(effective_source))
            }
            CookiePolicy::AllowAll => false,
        };
        let strip_set_cookie = strip_cookie_header;

        if !effective.enabled || resource_type == "document" {
            return RequestDecision {
                block: None,
                strip_cookie_header,
                strip_set_cookie,
                is_third_party,
            };
        }

        if effective.ad_block != AdBlockLevel::Disabled {
            let res = self.ads_trackers.check_network_request(&req);
            if res.should_block() {
                return RequestDecision {
                    block: Some(BlockedCategory::AdOrTracker),
                    strip_cookie_header,
                    strip_set_cookie,
                    is_third_party,
                };
            }
            if effective.ad_block == AdBlockLevel::Aggressive
                && !is_third_party
                && res.exception.is_none()
                && let Ok(agg_req) = AdblockRequest::new(
                    request_url,
                    "https://luna-aggressive-probe.invalid/",
                    resource_type,
                    method,
                )
            {
                let agg_res = self.ads_trackers.check_network_request(&agg_req);
                if agg_res.should_block() {
                    return RequestDecision {
                        block: Some(BlockedCategory::AdOrTracker),
                        strip_cookie_header,
                        strip_set_cookie,
                        is_third_party,
                    };
                }
            }
        }

        if effective.block_cookie_notices {
            let cookie_res = self.cookie_notices.check_network_request(&req);
            if cookie_res.should_block() {
                return RequestDecision {
                    block: Some(BlockedCategory::CookieNotice),
                    strip_cookie_header,
                    strip_set_cookie,
                    is_third_party,
                };
            }
        }

        RequestDecision {
            block: None,
            strip_cookie_header,
            strip_set_cookie,
            is_third_party,
        }
    }

    pub fn cosmetic_resources_for_url(
        &self,
        url: &str,
        effective: &EffectiveShields,
    ) -> CosmeticPayload {
        CosmeticPayload {
            ads: (effective.enabled && effective.ad_block != AdBlockLevel::Disabled)
                .then(|| self.ads_trackers.url_cosmetic_resources(url)),
            consent: (effective.enabled && effective.block_cookie_notices)
                .then(|| self.cookie_notices.url_cosmetic_resources(url)),
        }
    }

    pub fn cosmetic_selectors(
        &self,
        payload: &CosmeticPayload,
        classes: &[String],
        ids: &[String],
    ) -> (Vec<String>, Vec<String>) {
        let selectors =
            |engine: &Engine,
             site: &Option<adblock::cosmetic_filter_cache::UrlSpecificResources>| {
                let Some(site) = site else { return Vec::new() };
                let mut result: Vec<_> = site.hide_selectors.iter().cloned().collect();
                if !site.generichide {
                    result.extend(engine.hidden_class_id_selectors(classes, ids, &site.exceptions));
                }
                result.sort();
                result.dedup();
                result
            };
        (
            selectors(&self.ads_trackers, &payload.ads),
            selectors(&self.cookie_notices, &payload.consent),
        )
    }
}

pub fn is_local_or_private_host(host: &str) -> bool {
    let h = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".localhost") || h.ends_with(".local") {
        return true;
    }
    if let Ok(ip) = h.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified()
            }
            IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified() || v6.is_unique_local(),
        };
    }
    false
}

fn http_scheme(url: &str) -> Option<&str> {
    url.split_once(':').map(|(scheme, _)| scheme)
}

pub fn maybe_upgrade_https(
    uri: &str,
    effective: &EffectiveShields,
    fallback_hosts: &HashSet<String>,
) -> Option<String> {
    if !effective.enabled || !effective.https_upgrade {
        return None;
    }
    let mut url = url::Url::parse(uri).ok()?;
    if url.scheme() != "http" {
        return None;
    }
    let host = normalize_host(url.host_str()?)?;
    if is_local_or_private_host(&host) || fallback_hosts.contains(&host) {
        return None;
    }
    // Leave explicit non-80 HTTP dev ports untouched so local/custom ports stay reachable.
    if let Some(port) = url.port()
        && port != 80
    {
        return None;
    }
    url.set_scheme("https").ok()?;
    let _ = url.set_port(None);
    Some(url.to_string())
}

pub fn build_cosmetic_inject_js(page_url: &str, ads: &[String], consent: &[String]) -> String {
    let valid = |selectors: &[String]| -> Vec<String> {
        selectors
            .iter()
            .map(String::as_str)
            .filter(|s| !s.is_empty() && !s.contains('{') && !s.contains('}') && s.len() < 512)
            .take(1500)
            .map(str::to_owned)
            .collect()
    };
    let ads = serde_json::json!(valid(ads));
    let consent = serde_json::json!(valid(consent));
    let expected = serde_json::json!(page_url);
    format!(
        r#"(() => {{
  try {{
    if (location.href !== {expected}) return;
    const consent = {consent};
    const sels = [...new Set([...{ads}, ...consent])];
    if (sels.length) {{
      const rules = [];
      for (const selector of sels) {{
        rules.push(selector + "{{display:none!important;visibility:hidden!important}}");
      }}
      const css = rules.join("\n");
      if (document.adoptedStyleSheets && typeof CSSStyleSheet === "function") {{
        let sheet = window.__lunaShieldsSheet;
        if (!sheet) {{
          sheet = new CSSStyleSheet();
          window.__lunaShieldsSheet = sheet;
          document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
        }}
        sheet.replaceSync(css);
      }} else {{
        let st = document.querySelector('style[data-luna-shields="cosmetic"]');
        if (!st) {{
          st = document.createElement("style");
          st.setAttribute("data-luna-shields", "cosmetic");
          (document.head || document.documentElement).appendChild(st);
        }}
        st.textContent = css;
      }}
    }}
    if (consent.length) {{
      {SCROLL_UNLOCK_BODY_JS}
    }}
  }} catch (_) {{}}
}})()"#,
    )
}

pub const GATHER_CLASSES_IDS_JS: &str = r#"(() => {
  try {
    const classes = new Set();
    const ids = new Set();
    const nodes = document.querySelectorAll("[class],[id]");
    const limit = Math.min(nodes.length, 4000);
    for (let i = 0; i < limit; i++) {
      const el = nodes[i];
      if (el.id && ids.size < 1500) ids.add(el.id);
      if (el.classList && classes.size < 2500) {
        for (const c of el.classList) {
          if (c && classes.size < 2500) classes.add(c);
        }
      }
    }
    return JSON.stringify({ classes: [...classes], ids: [...ids] });
  } catch (_) {
    return '{"classes":[],"ids":[]}';
  }
})()"#;

const SCROLL_UNLOCK_BODY_JS: &str = r##"
    const unlockScroll = () => {
      const hiddenBanner = consent.some(selector => {
        try {
          const node = document.querySelector(selector);
          return node && getComputedStyle(node).display === "none";
        } catch (_) { return false; }
      });
      if (!hiddenBanner) return;
      for (const target of [document.documentElement, document.body]) {
        if (!target) continue;
        const st = getComputedStyle(target);
        if (st.overflow === "hidden" || st.overflowY === "hidden") {
          target.style.setProperty("overflow", "auto", "important");
          target.style.setProperty("overflow-y", "auto", "important");
        }
        if (st.position === "fixed" && target.scrollHeight > window.innerHeight) {
          target.style.setProperty("position", "static", "important");
        }
        for (const cls of ["modal-open", "no-scroll", "noscroll", "overflow-hidden", "didomi-popup-open", "sp-message-open"]) {
          target.classList.remove(cls);
        }
      }
    };
    unlockScroll();
    if (!window.__lunaScrollUnlockScheduled) {
      window.__lunaScrollUnlockScheduled = true;
      setTimeout(unlockScroll, 650);
    }
"##;

pub fn build_cookie_block_doc_script(block_all: bool) -> &'static str {
    if block_all {
        r#"(() => {
  try {
    Object.defineProperty(document, "cookie", {
      get: () => "",
      set: () => "",
      configurable: true
    });
  } catch (_) {}
})();"#
    } else {
        ""
    }
}

pub fn filter_lists_dir(root_dir: &Path) -> PathBuf {
    root_dir.join("shields").join("filter_lists")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct FilterMeta {
    format_version: u32,
    last_updated_unix_s: u64,
    #[serde(default)]
    etags: HashMap<String, String>,
    #[serde(default)]
    last_modified: HashMap<String, String>,
}

fn read_meta(dir: &Path) -> Option<FilterMeta> {
    let bytes = fs::read(dir.join("meta.json")).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn ensure_list_text(dir: &Path, file_name: &str, builtin: &str) -> String {
    let path = dir.join(file_name);
    if let Ok(text) = fs::read_to_string(&path)
        && !text.is_empty()
    {
        return text;
    }
    let _ = fs::write(&path, builtin);
    builtin.to_owned()
}

fn write_dat_cache(dir: &Path, engine: &ShieldsEngine) -> Result<()> {
    write_bytes_atomic(dir, "ads_trackers.dat", &engine.ads_trackers.serialize())?;
    write_bytes_atomic(
        dir,
        "cookie_notices.dat",
        &engine.cookie_notices.serialize(),
    )?;
    Ok(())
}

fn write_bytes_atomic(dir: &Path, name: &str, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    let mut file = fs::File::create(&tmp)?;
    file.write_all(data)?;
    file.flush()?;
    file.sync_all()?;
    drop(file);
    fs::rename(tmp, dir.join(name))?;
    Ok(())
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn try_update_lists(dir: &Path) -> Option<Arc<ShieldsEngine>> {
    let mut meta = read_meta(dir).unwrap_or(FilterMeta {
        format_version: DAT_FORMAT_VERSION,
        last_updated_unix_s: 0,
        etags: HashMap::new(),
        last_modified: HashMap::new(),
    });
    let mut updates = Vec::new();

    for (key, file_name, url) in FILTER_SOURCES {
        let etag = meta.etags.get(key).map(String::as_str);
        let last_mod = meta.last_modified.get(key).map(String::as_str);
        match winhttp_fetch_list(url, etag, last_mod) {
            Ok(FetchOutcome::NotModified) => {}
            Ok(FetchOutcome::Updated {
                text,
                etag,
                last_modified,
            }) => {
                updates.push((key, file_name, text, etag, last_modified));
            }
            Err(_) => return None,
        }
    }

    meta.format_version = DAT_FORMAT_VERSION;
    meta.last_updated_unix_s = unix_now_secs();
    if updates.is_empty() {
        let _ = preferences::save_json(dir, "meta.json", &meta);
        return None;
    }

    // Invalidate the compiled cache before replacing any source, so an
    // interrupted refresh recompiles from disk on the next launch.
    let invalid_meta = FilterMeta {
        format_version: 0,
        last_updated_unix_s: 0,
        ..meta.clone()
    };
    preferences::save_json(dir, "meta.json", &invalid_meta).ok()?;
    for (key, file_name, text, etag, last_modified) in updates {
        write_bytes_atomic(dir, file_name, text.as_bytes()).ok()?;
        meta.etags.remove(key);
        meta.last_modified.remove(key);
        if let Some(value) = etag {
            meta.etags.insert(key.to_owned(), value);
        }
        if let Some(value) = last_modified {
            meta.last_modified.insert(key.to_owned(), value);
        }
    }
    let easylist = ensure_list_text(dir, "easylist.txt", EASYLIST_BUILTIN);
    let easyprivacy = ensure_list_text(dir, "easyprivacy.txt", EASYPRIVACY_BUILTIN);
    let cookie = ensure_list_text(dir, "easylist-cookie.txt", EASYLIST_COOKIE_BUILTIN);
    let engine = ShieldsEngine::compile_from_texts(&easylist, &easyprivacy, &cookie);
    if write_dat_cache(dir, &engine).is_ok() {
        let _ = preferences::save_json(dir, "meta.json", &meta);
    }
    Some(Arc::new(engine))
}

enum FetchOutcome {
    NotModified,
    Updated {
        text: String,
        etag: Option<String>,
        last_modified: Option<String>,
    },
}

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn winhttp_fetch_list(
    raw_url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> std::result::Result<FetchOutcome, String> {
    let parsed = url::Url::parse(raw_url).map_err(|e| e.to_string())?;
    let host_str = parsed.host_str().ok_or("Missing host")?;
    let port = parsed.port_or_known_default().unwrap_or(443);
    let path_and_query = match parsed.query() {
        Some(q) => format!("{}?{}", parsed.path(), q),
        None => parsed.path().to_owned(),
    };
    unsafe {
        let agent = super::window::wide("LunaShieldsUpdater/0.1");
        let session = WinHttpHandle(WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if session.0.is_null() {
            return Err("WinHttpOpen failed".into());
        }
        let _ = WinHttpSetTimeouts(session.0, 5_000, 5_000, 10_000, 15_000);
        let host = super::window::wide(host_str);
        let connect = WinHttpHandle(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), port, 0));
        if connect.0.is_null() {
            return Err("WinHttpConnect failed".into());
        }
        let verb = super::window::wide("GET");
        let object = super::window::wide(&path_and_query);
        let flags = if parsed.scheme() == "https" {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let request = WinHttpHandle(WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(object.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        ));
        if request.0.is_null() {
            return Err("WinHttpOpenRequest failed".into());
        }
        let mut req_headers = String::new();
        if let Some(tag) = etag {
            req_headers.push_str(&format!("If-None-Match: {tag}\r\n"));
        }
        if let Some(lm) = last_modified {
            req_headers.push_str(&format!("If-Modified-Since: {lm}\r\n"));
        }
        if !req_headers.is_empty() {
            let wide_h = super::window::wide(&req_headers);
            let _ = WinHttpAddRequestHeaders(
                request.0,
                &wide_h[..wide_h.len() - 1],
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            );
        }
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(|e| e.to_string())?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|e| e.to_string())?;

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .map_err(|e| e.to_string())?;

        if status == 304 {
            return Ok(FetchOutcome::NotModified);
        }
        if status != 200 {
            return Err(format!("Unexpected HTTP status {status}"));
        }
        let new_etag = query_response_header(request.0, WINHTTP_QUERY_ETAG);
        let new_lm = query_response_header(request.0, WINHTTP_QUERY_LAST_MODIFIED);

        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let mut available: u32 = 0;
            WinHttpQueryDataAvailable(request.0, &mut available).map_err(|e| e.to_string())?;
            if available == 0 {
                break;
            }
            let to_read = (available as usize).min(buf.len()) as u32;
            let mut read: u32 = 0;
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), to_read, &mut read)
                .map_err(|e| e.to_string())?;
            if read == 0 {
                break;
            }
            if out.len() + read as usize > MAX_LIST_BYTES {
                return Err("Filter list exceeded size limit".into());
            }
            out.extend_from_slice(&buf[..read as usize]);
        }
        let text = String::from_utf8(out).map_err(|e| e.to_string())?;
        if !text.trim_start_matches('\u{feff}').starts_with("[Adblock") {
            return Err("Response did not contain an Adblock filter list".into());
        }
        Ok(FetchOutcome::Updated {
            text,
            etag: new_etag,
            last_modified: new_lm,
        })
    }
}

unsafe fn query_response_header(request: *mut c_void, query: u32) -> Option<String> {
    let mut len: u32 = 0;
    let _ = unsafe {
        WinHttpQueryHeaders(
            request,
            query,
            PCWSTR::null(),
            None,
            &mut len,
            std::ptr::null_mut(),
        )
    };
    if len == 0 || len > 2048 {
        return None;
    }
    let mut buf = vec![0u16; (len as usize) / 2 + 1];
    let mut actual_len = (buf.len() * 2) as u32;
    unsafe {
        WinHttpQueryHeaders(
            request,
            query,
            PCWSTR::null(),
            Some(buf.as_mut_ptr().cast()),
            &mut actual_len,
            std::ptr::null_mut(),
        )
        .ok()?;
    }
    let words = (actual_len as usize) / 2;
    let s = String::from_utf16_lossy(&buf[..words]);
    let trimmed = s.trim_end_matches('\0').trim().to_owned();
    (!trimmed.is_empty()).then_some(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "luna-shields-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ))
    }

    #[test]
    fn builtin_lists_block_ads_trackers_and_cookie_notices() {
        let engine = ShieldsEngine::from_builtin();
        let eff = EffectiveShields {
            host: "news.example.com".into(),
            enabled: true,
            ad_block: AdBlockLevel::Standard,
            cookie_policy: CookiePolicy::BlockCrossSite,
            block_cookie_notices: true,
            https_upgrade: true,
        };

        let ad_res = engine.evaluate_request(
            &eff,
            "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js",
            "https://news.example.com/",
            "script",
            "GET",
        );
        assert_eq!(ad_res.block, Some(BlockedCategory::AdOrTracker));
        assert!(ad_res.strip_cookie_header);

        let tracker_res = engine.evaluate_request(
            &eff,
            "https://www.google-analytics.com/analytics.js",
            "https://news.example.com/",
            "script",
            "GET",
        );
        assert_eq!(tracker_res.block, Some(BlockedCategory::AdOrTracker));

        let same_site = engine.evaluate_request(
            &eff,
            "https://news.example.com/assets/app.js",
            "https://news.example.com/",
            "script",
            "GET",
        );
        assert_eq!(same_site.block, None);
        assert!(!same_site.strip_cookie_header);

        let doc_nav = engine.evaluate_request(
            &eff,
            "https://news.example.com/",
            "https://news.example.com/",
            "document",
            "GET",
        );
        assert_eq!(doc_nav.block, None);
        assert!(!doc_nav.strip_cookie_header);
    }

    #[test]
    fn cookie_policy_modes_and_shields_down() {
        let engine = ShieldsEngine::from_builtin();
        let mut cfg = ShieldsConfig::default();
        cfg.site_overrides.insert(
            "bank.example.com".into(),
            SiteOverride {
                enabled: false,
                ..Default::default()
            },
        );

        let bank = cfg.resolve("bank.example.com");
        assert!(!bank.enabled);
        assert_eq!(bank.ad_block, AdBlockLevel::Disabled);
        assert_eq!(bank.cookie_policy, CookiePolicy::AllowAll);
        let bank_res = engine.evaluate_request(
            &bank,
            "https://www.google-analytics.com/analytics.js",
            "https://bank.example.com/",
            "script",
            "GET",
        );
        assert_eq!(bank_res.block, None);
        assert!(!bank_res.strip_cookie_header);

        let strict = EffectiveShields {
            host: "strict.example.com".into(),
            enabled: true,
            ad_block: AdBlockLevel::Standard,
            cookie_policy: CookiePolicy::BlockAll,
            block_cookie_notices: true,
            https_upgrade: true,
        };
        let strict_1p = engine.evaluate_request(
            &strict,
            "https://strict.example.com/api/me",
            "https://strict.example.com/",
            "fetch",
            "GET",
        );
        assert!(strict_1p.strip_cookie_header);
        assert!(strict_1p.strip_set_cookie);
    }

    #[test]
    fn persistent_and_inprivate_config_isolation() -> Result<()> {
        let dir = temp_dir("cfg");
        fs::create_dir_all(&dir)?;

        let mut store = ShieldsConfigStore::load_persistent(dir.clone())?;
        store.set_site_enabled("bank.example.com", false)?;
        let saved_text = fs::read_to_string(dir.join(CONFIG_FILE))?;
        assert!(saved_text.contains("bank.example.com"));

        let reloaded = ShieldsConfigStore::load_persistent(dir.clone())?;
        assert!(!reloaded.config.resolve("bank.example.com").enabled);
        assert!(reloaded.config.resolve("other.example.com").enabled);

        let mut priv_store =
            ShieldsConfigStore::load_private(reloaded.config.global_defaults.clone());
        priv_store.set_site_enabled("private-only.example.com", false)?;
        assert!(
            !priv_store
                .config
                .resolve("private-only.example.com")
                .enabled
        );
        let after_priv = fs::read_to_string(dir.join(CONFIG_FILE))?;
        assert!(!after_priv.contains("private-only.example.com"));

        fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn https_upgrade_skips_loopback_and_fallback_hosts() {
        let eff = EffectiveShields {
            host: "example.com".into(),
            enabled: true,
            ad_block: AdBlockLevel::Standard,
            cookie_policy: CookiePolicy::BlockCrossSite,
            block_cookie_notices: true,
            https_upgrade: true,
        };
        let mut fallback = HashSet::new();
        assert_eq!(
            maybe_upgrade_https("http://example.com/path?a=1", &eff, &fallback).as_deref(),
            Some("https://example.com/path?a=1")
        );
        assert_eq!(
            maybe_upgrade_https("http://example.com:80/test", &eff, &fallback).as_deref(),
            Some("https://example.com/test")
        );
        assert_eq!(
            maybe_upgrade_https("http://127.0.0.1:8080/test", &eff, &fallback),
            None
        );
        assert_eq!(
            maybe_upgrade_https("http://localhost/test", &eff, &fallback),
            None
        );

        fallback.insert("example.com".into());
        assert_eq!(
            maybe_upgrade_https("http://example.com/path", &eff, &fallback),
            None
        );
    }

    #[test]
    fn cosmetic_injection_and_scroll_unlock_build() {
        let engine = ShieldsEngine::from_builtin();
        let eff = EffectiveShields {
            host: "example.com".into(),
            enabled: true,
            ad_block: AdBlockLevel::Standard,
            cookie_policy: CookiePolicy::BlockCrossSite,
            block_cookie_notices: true,
            https_upgrade: true,
        };
        let payload = engine.cosmetic_resources_for_url("https://example.com/", &eff);
        let (ads, consent) = engine.cosmetic_selectors(
            &payload,
            &[
                "ADBox".into(),
                "cookie-banner".into(),
                "normal-content".into(),
            ],
            &["onetrust-consent-sdk".into()],
        );
        assert!(
            ads.iter().any(|s| s.contains("ADBox")),
            "expected cosmetic selector for ADBox, got {ads:?}"
        );
        assert!(consent.iter().any(|s| s.contains("onetrust-consent-sdk")));
        let js = build_cosmetic_inject_js("https://example.com/", &ads, &consent);
        assert!(js.contains("display:none!important"));
        assert!(js.contains("overflow"));
    }

    #[test]
    fn generic_cosmetic_rules_keep_their_own_exceptions_and_site_rules() {
        let engine = ShieldsEngine::compile_from_texts(
            "##.ad\n##.shared\nexample.com##.site-ad\n@@||example.com^$generichide",
            "",
            "##.consent\n##.shared\nexample.com#@#.shared\nexample.com##.site-consent",
        );
        let effective = ShieldsConfig::default().resolve("example.com");
        let payload = engine.cosmetic_resources_for_url("https://example.com/", &effective);
        let classes = ["ad".into(), "shared".into(), "consent".into()];
        let (ads, consent) = engine.cosmetic_selectors(&payload, &classes, &[]);
        assert_eq!(ads, [".site-ad"]);
        assert_eq!(consent, [".consent", ".site-consent"]);
    }
}
