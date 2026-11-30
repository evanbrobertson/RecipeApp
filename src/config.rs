//! Settings from the environment. The `NUXT_*` names from the previous version are still
//! read so existing deployments keep their password and keys.

use std::path::PathBuf;

use axum::http::HeaderMap;

/// The reverse proxy in front of the server. Its forwarded headers are trusted; without one
/// they are whatever the client sent, so they are ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proxy {
    /// Railway: the client's address is `X-Real-IP`, else the last `X-Forwarded-For` hop.
    Railway,
    /// Fly.io: the client's address is `Fly-Client-IP`, else the last `X-Forwarded-For` hop.
    /// Fly's proxy doesn't set `X-Real-IP`, so one there came from the client and is never read.
    Fly,
}

impl Proxy {
    /// `TRUSTED_PROXY` (`railway`, `fly` or `none`); without it, the platform the server
    /// runs on, from the variables Railway and Fly set themselves.
    fn from_env() -> Option<Self> {
        match env(&["TRUSTED_PROXY"])
            .map(|p| p.to_ascii_lowercase())
            .as_deref()
        {
            Some("railway") => Some(Self::Railway),
            Some("fly") => Some(Self::Fly),
            Some("none") => None,
            Some(other) => {
                tracing::warn!("Unknown TRUSTED_PROXY \"{other}\" (use railway, fly or none)");
                None
            }
            None if env(&["RAILWAY_ENVIRONMENT"]).is_some() => Some(Self::Railway),
            None if env(&["FLY_APP_NAME"]).is_some() => Some(Self::Fly),
            None => None,
        }
    }
}

/// Which AI API powers Wee Chef (parsing pasted text, Try next blurbs and ideas).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlmProvider {
    Anthropic,
    OpenAi,
    DeepSeek,
}

impl LlmProvider {
    pub fn label(self) -> &'static str {
        match self {
            Self::Anthropic => "Claude",
            Self::OpenAi => "OpenAI",
            Self::DeepSeek => "DeepSeek",
        }
    }

    /// The provider as OpenTelemetry's `gen_ai.provider.name` names it, for Sentry.
    pub fn otel_name(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
            Self::DeepSeek => "deepseek",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "anthropic" | "claude" => Some(Self::Anthropic),
            "openai" => Some(Self::OpenAi),
            "deepseek" => Some(Self::DeepSeek),
            _ => None,
        }
    }

    /// (key env vars, model env vars, base URL env var, default model, default base URL)
    fn env_names(
        self,
    ) -> (
        &'static [&'static str],
        &'static [&'static str],
        &'static str,
        &'static str,
        &'static str,
    ) {
        match self {
            Self::Anthropic => (
                &["ANTHROPIC_API_KEY", "NUXT_ANTHROPIC_API_KEY"],
                &["ANTHROPIC_MODEL", "NUXT_ANTHROPIC_MODEL"],
                "ANTHROPIC_BASE_URL",
                "claude-sonnet-5",
                "https://api.anthropic.com",
            ),
            Self::OpenAi => (
                &["OPENAI_API_KEY"],
                &["OPENAI_MODEL"],
                "OPENAI_BASE_URL",
                // gpt-5-mini shuts down 2026-12-11. OpenAI's listed replacement (gpt-5.6-terra)
                // costs about 8x more; Luna (the nano successor) reads images and does
                // structured output for less than gpt-5-mini did
                "gpt-5.6-luna",
                "https://api.openai.com/v1",
            ),
            Self::DeepSeek => (
                &["DEEPSEEK_API_KEY"],
                &["DEEPSEEK_MODEL"],
                "DEEPSEEK_BASE_URL",
                // The legacy deepseek-chat name is gone; Flash is also the only one that takes images
                "deepseek-flash",
                "https://api.deepseek.com",
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub struct LlmConfig {
    pub provider: LlmProvider,
    pub api_key: String,
    pub model: String,
    /// No trailing slash. Anthropic's is the host; OpenAI-style ones include the version path.
    pub base_url: String,
    /// `VISION_MODEL`: the model that reads recipe photos, when it isn't the default
    /// (see [`LlmConfig::vision_model`]).
    pub vision_model: Option<String>,
}

impl LlmConfig {
    /// A provider with its default model and base URL.
    pub fn new(provider: LlmProvider, api_key: impl Into<String>) -> Self {
        let (_, _, _, model, base_url) = provider.env_names();
        Self {
            provider,
            api_key: api_key.into(),
            model: model.into(),
            base_url: base_url.into(),
            vision_model: None,
        }
    }

    /// The model that reads recipe photos: `VISION_MODEL`, else the main model, except on
    /// DeepSeek, where only the Flash model takes images.
    pub fn vision_model(&self) -> &str {
        match (&self.vision_model, self.provider) {
            (Some(model), _) => model,
            (None, LlmProvider::DeepSeek) => "deepseek-flash",
            (None, _) => &self.model,
        }
    }
}

/// TypeSafe's Jev classifier, behind Wee Chef's import checks (`src/checks.rs`).
#[derive(Debug, Clone)]
pub struct TypesafeConfig {
    pub api_key: String,
    /// No trailing slash; requests go to `{base_url}/v1/systemone`.
    pub base_url: String,
    /// Pinned: the confidence thresholds in `checks.rs` are tuned for this version.
    pub model: String,
}

impl TypesafeConfig {
    pub const DEFAULT_BASE_URL: &str = "https://api.typesafe.ai";
    pub const DEFAULT_MODEL: &str = "jev-1.13.0";

    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            base_url: Self::DEFAULT_BASE_URL.into(),
            model: Self::DEFAULT_MODEL.into(),
        }
    }
}

/// How people sign in (`AUTH_MODE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMode {
    /// One shared `APP_PASSWORD` (or none) for the one recipe box: the default.
    Password,
    /// Accounts with an email and password, in households (see `crate::accounts`).
    Accounts,
    /// The hosted edition: accounts and households (organizations) live in Better Auth,
    /// the `auth/` service, which the server asks and proxies to (see `crate::hosted`).
    Hosted,
}

#[derive(Debug, Clone)]
pub struct Config {
    /// `AUTH_MODE`: `password` (the default) or `accounts`.
    pub auth_mode: AuthMode,
    /// With accounts, whether anyone may make an account (and a household of their own):
    /// `SIGNUP=open`. Off by default: only the first account (the setup) is made.
    pub open_signup: bool,
    /// With accounts, where `accounts.db` is (next to the database). None = in memory.
    pub accounts_db: Option<PathBuf>,
    /// Where `sites.db` is (next to the database): what worked the last time a recipe was
    /// read from each host, and when Wee Chef last looked at its terms (see `src/sites.rs`,
    /// `site_terms`). None = in memory.
    pub sites_db: Option<PathBuf>,
    /// `SCRAPE_SITE_MEMORY=off`: don't remember (or use) how each site was read last time.
    pub scrape_site_memory: bool,
    /// `POPULAR=off`: no Popular links (see `src/popular.rs`).
    pub popular: bool,
    /// `POPULAR_MIN_HOUSEHOLDS`: how many households must have saved a link before it's
    /// Popular (at least 2, default 3).
    pub popular_min_households: usize,
    /// Whether a link to a private address may be fetched. Off, always, outside the tests:
    /// they serve recipes from `127.0.0.1`.
    pub scrape_allow_private: bool,
    /// Hosted: the auth service's internal URL (`AUTH_SERVICE_URL`), e.g.
    /// `http://crumb-auth.railway.internal:3100`.
    pub auth_service_url: Option<String>,
    /// Hosted: the secret shared with the auth service for its `/internal/*` endpoints
    /// (`AUTH_INTERNAL_SECRET`).
    pub auth_internal_secret: Option<String>,
    /// Hosted: the email whose own household gets the database Crumb already had
    /// (household 1) when it's first seen (`HOSTED_HOME_OWNER`). Unset, every household
    /// starts empty and the old database is left alone.
    pub hosted_home_owner: Option<String>,
    /// Sign in with Google and Apple, when their keys are set (see `crate::social`).
    pub social: Vec<crate::social::Provider>,
    /// Password for the web UI and the Claude connector. None = no auth (local dev only).
    pub app_password: Option<String>,
    /// Random bytes mixed into the password-mode session key (`session.secret` beside the
    /// database), so a session cookie can't be used to guess the password offline.
    pub session_secret: Vec<u8>,
    /// The AI API, when a key is configured.
    pub llm: Option<LlmConfig>,
    /// Model for "Try next" blurbs; defaults to the provider's model.
    pub suggest_model: Option<String>,
    /// Wee Chef's re-ranking of "Try next" (on whenever an AI API is configured, unless
    /// SUGGESTIONS_AI=off).
    pub suggestions_ai: bool,
    /// Wee Chef's recipe idea (a dish not in the box) joins Try next on about one day in
    /// this many; 0 never. Not an env var: tests set 1 to see it every day.
    pub idea_one_in: u32,
    /// Wee Chef's import checks: on with a TYPESAFE_API_KEY, unless CHECKS_AI=off.
    pub typesafe: Option<TypesafeConfig>,
    pub site_url: Option<String>,
    /// What OpenAI asks to be served at `/.well-known/openai-apps-challenge` to verify the
    /// domain before a ChatGPT plugin is submitted.
    pub openai_apps_challenge: Option<String>,
    pub railway_domain: Option<String>,
    /// The proxy whose forwarded headers are trusted (`TRUSTED_PROXY`, else detected).
    pub proxy: Option<Proxy>,
    pub web_dist: PathBuf,
    /// Where resized recipe photos are kept (`img-cache/` next to the database).
    /// None = resize on every request.
    pub image_cache: Option<PathBuf>,
    /// yt-dlp, ffmpeg and whisper.cpp for recipes from cooking videos (`src/video.rs`).
    pub video: crate::video::VideoTools,
    /// How many videos are downloaded and read at once (`VIDEO_WORKERS`, default 1). Each
    /// needs about 400 MB at its peak, so this is what to raise on a bigger machine.
    pub video_workers: usize,
    /// How many more may wait for a worker (`VIDEO_QUEUE_MAX`, default 4 per worker); past
    /// that an import is refused with a 429.
    pub video_queue_max: usize,
    /// Threads per whisper.cpp run (`WHISPER_THREADS`); default the cores split between
    /// the workers.
    pub whisper_threads: Option<usize>,
    /// `SCRAPE_RELAYS`: base URLs of `crumb-relay`s, asked for a page when the server's own
    /// fetches were both blocked (see `src/relay.rs`).
    pub scrape_relays: Vec<String>,
    /// `SCRAPE_RELAY_TOKEN`: the bearer token the relays were started with.
    pub scrape_relay_token: Option<String>,
    /// `SCRAPE_RELAY_PROXY`: a proxy to reach the relays through (`socks5h://...` for a
    /// Tailscale sidecar in userspace mode). None = directly.
    pub scrape_relay_proxy: Option<String>,
    /// Where households other than the home one keep their databases (`households/` next
    /// to the database). None = in memory.
    pub households_dir: Option<PathBuf>,
    /// `TERMS_CHECK=off` turns Wee Chef's terms-of-service check off.
    pub terms_check: bool,
    /// `TERMS_ISSUES_TOKEN`: a GitHub token that may write issues, for the check's suggestions.
    pub terms_issues_token: Option<String>,
    /// `TERMS_ISSUES_REPO`: the repository (`owner/name`) those issues go to.
    pub terms_issues_repo: String,
    /// GitHub's API. Not an env var: tests point it at a stub.
    pub github_api: String,
    pub host: String,
    pub port: u16,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            auth_mode: AuthMode::Password,
            open_signup: false,
            accounts_db: None,
            sites_db: None,
            scrape_site_memory: true,
            popular: true,
            popular_min_households: 3,
            scrape_allow_private: false,
            auth_service_url: None,
            auth_internal_secret: None,
            hosted_home_owner: None,
            social: Vec::new(),
            app_password: None,
            session_secret: {
                use rand::RngCore;
                let mut secret = vec![0u8; 32];
                rand::thread_rng().fill_bytes(&mut secret);
                secret
            },
            llm: None,
            suggest_model: None,
            suggestions_ai: true,
            idea_one_in: 3,
            typesafe: None,
            site_url: None,
            openai_apps_challenge: None,
            railway_domain: None,
            proxy: None,
            web_dist: PathBuf::from("web/dist"),
            image_cache: None,
            video: crate::video::VideoTools::default(),
            video_workers: 1,
            video_queue_max: 4,
            whisper_threads: None,
            scrape_relays: Vec::new(),
            scrape_relay_token: None,
            scrape_relay_proxy: None,
            households_dir: None,
            terms_check: true,
            terms_issues_token: None,
            terms_issues_repo: "evanbrobertson/RecipeApp".into(),
            github_api: "https://api.github.com".into(),
            host: "0.0.0.0".into(),
            port: 3000,
        }
    }
}

fn env(keys: &[&str]) -> Option<String> {
    keys.iter()
        .filter_map(|k| std::env::var(k).ok())
        .map(|v| v.trim().to_string())
        .find(|v| !v.is_empty())
}

/// A whole number of at least `min` (a typo is warned about and ignored).
fn count(keys: &[&str], min: usize) -> Option<usize> {
    let raw = env(keys)?;
    match raw.parse::<usize>() {
        Ok(n) if n >= min => Some(n),
        _ => {
            tracing::warn!(
                "{} should be a whole number of at least {min}, not \"{raw}\"",
                keys[0]
            );
            None
        }
    }
}

pub(crate) fn switched_off(key: &str) -> bool {
    env(&[key]).is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "off" | "false" | "0"))
}

/// The relay addresses in a comma-separated list, without trailing slashes. Ones that aren't
/// http(s) addresses are warned about and dropped.
fn relay_urls(list: &str) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    for item in list.split(',').map(str::trim).filter(|u| !u.is_empty()) {
        let url = item.trim_end_matches('/');
        let ok = url::Url::parse(url)
            .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some());
        if !ok {
            tracing::warn!("SCRAPE_RELAYS: \"{item}\" isn't an http(s) address, ignored");
        } else if !urls.iter().any(|u| u == url) {
            urls.push(url.to_string());
        }
    }
    urls
}

fn typesafe_from_env() -> Option<TypesafeConfig> {
    if switched_off("CHECKS_AI") {
        return None;
    }
    let mut ts = TypesafeConfig::new(env(&["TYPESAFE_API_KEY"])?);
    if let Some(url) = env(&["TYPESAFE_BASE_URL"]) {
        ts.base_url = url.trim_end_matches('/').to_string();
    }
    if let Some(model) = env(&["TYPESAFE_MODEL"]) {
        ts.model = model;
    }
    Some(ts)
}

/// `LLM_PROVIDER` picks the provider; without it, the first provider with a key wins
/// (Anthropic, then OpenAI, then DeepSeek).
fn llm_from_env() -> Option<LlmConfig> {
    let all = [
        LlmProvider::Anthropic,
        LlmProvider::OpenAi,
        LlmProvider::DeepSeek,
    ];
    let chosen = match env(&["LLM_PROVIDER"]) {
        Some(name) => match LlmProvider::from_name(&name) {
            Some(p) => vec![p],
            None => {
                tracing::warn!(
                    "Unknown LLM_PROVIDER \"{name}\" (use anthropic, openai or deepseek)"
                );
                all.to_vec()
            }
        },
        None => all.to_vec(),
    };
    chosen.into_iter().find_map(|provider| {
        let (keys, models, base, _, _) = provider.env_names();
        let mut llm = LlmConfig::new(provider, env(keys)?);
        if let Some(model) = env(models) {
            llm.model = model;
        }
        if let Some(url) = env(&[base]) {
            llm.base_url = url.trim_end_matches('/').to_string();
        }
        llm.vision_model = env(&["VISION_MODEL"]);
        Some(llm)
    })
}

impl Config {
    pub fn from_env() -> Self {
        let d = Config::default();
        let auth_mode = match env(&["AUTH_MODE"])
            .map(|m| m.to_ascii_lowercase())
            .as_deref()
        {
            None | Some("password") => AuthMode::Password,
            Some("accounts") => AuthMode::Accounts,
            Some("hosted") => AuthMode::Hosted,
            Some(other) => {
                tracing::warn!("Unknown AUTH_MODE \"{other}\" (use password, accounts or hosted)");
                AuthMode::Password
            }
        };
        let video_workers = count(&["VIDEO_WORKERS"], 1).unwrap_or(d.video_workers);
        Self {
            auth_mode,
            open_signup: env(&["SIGNUP"]).is_some_and(|v| v.eq_ignore_ascii_case("open")),
            accounts_db: Some(crate::accounts::accounts_db_path(
                &crate::db::database_path(),
            )),
            sites_db: Some(crate::sites::sites_db_path(&crate::db::database_path())),
            scrape_site_memory: !switched_off("SCRAPE_SITE_MEMORY"),
            popular: !switched_off("POPULAR"),
            popular_min_households: count(&["POPULAR_MIN_HOUSEHOLDS"], 2)
                .unwrap_or(d.popular_min_households),
            scrape_allow_private: false,
            auth_service_url: env(&["AUTH_SERVICE_URL"]).map(|u| u.trim_end_matches('/').into()),
            auth_internal_secret: env(&["AUTH_INTERNAL_SECRET"]),
            hosted_home_owner: env(&["HOSTED_HOME_OWNER"]),
            social: crate::social::Provider::from_env(env),
            app_password: env(&["APP_PASSWORD", "NUXT_APP_PASSWORD"]),
            session_secret: crate::auth::load_session_secret(&crate::db::database_path()),
            llm: llm_from_env(),
            suggest_model: env(&["SUGGEST_MODEL"]),
            suggestions_ai: !switched_off("SUGGESTIONS_AI"),
            idea_one_in: d.idea_one_in,
            typesafe: typesafe_from_env(),
            site_url: env(&["SITE_URL", "NUXT_PUBLIC_SITE_URL"]),
            openai_apps_challenge: env(&["OPENAI_APPS_CHALLENGE"]),
            railway_domain: env(&["RAILWAY_PUBLIC_DOMAIN"]),
            proxy: Proxy::from_env(),
            web_dist: env(&["WEB_DIST"]).map(PathBuf::from).unwrap_or(d.web_dist),
            image_cache: Some(crate::db::image_cache_dir(&crate::db::database_path())),
            video: crate::video::VideoTools::from_env(),
            video_workers,
            video_queue_max: count(&["VIDEO_QUEUE_MAX"], 0).unwrap_or(4 * video_workers),
            whisper_threads: count(&["WHISPER_THREADS"], 1),
            scrape_relays: relay_urls(env(&["SCRAPE_RELAYS"]).as_deref().unwrap_or("")),
            scrape_relay_token: env(&["SCRAPE_RELAY_TOKEN"]),
            scrape_relay_proxy: env(&["SCRAPE_RELAY_PROXY"]),
            households_dir: Some(crate::households::households_dir(
                &crate::db::database_path(),
            )),
            terms_check: !switched_off("TERMS_CHECK"),
            terms_issues_token: env(&["TERMS_ISSUES_TOKEN"]),
            terms_issues_repo: env(&["TERMS_ISSUES_REPO"]).unwrap_or(d.terms_issues_repo),
            github_api: d.github_api,
            host: env(&["HOST"]).unwrap_or(d.host),
            port: env(&["PORT"])
                .and_then(|p| p.parse().ok())
                .unwrap_or(d.port),
        }
    }

    /// Whether signing in is needed: always with accounts, else when there's a password.
    pub fn auth_enabled(&self) -> bool {
        self.auth_mode != AuthMode::Password || self.app_password.is_some()
    }

    /// Self-hosted accounts (`AUTH_MODE=accounts`).
    pub fn accounts(&self) -> bool {
        self.auth_mode == AuthMode::Accounts
    }

    /// The hosted edition (`AUTH_MODE=hosted`).
    pub fn hosted(&self) -> bool {
        self.auth_mode == AuthMode::Hosted
    }

    /// Public origin of the app, used for OAuth metadata and the connector URL.
    pub fn public_origin(&self, headers: &HeaderMap) -> String {
        if let Some(url) = &self.site_url {
            return url.trim_end_matches('/').to_string();
        }
        if let Some(domain) = &self.railway_domain {
            return format!("https://{domain}");
        }
        // Forwarded headers are whatever the client sent unless a proxy we trust sets them
        let first = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.split(',').next())
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let forwarded = |name: &str| first(name).filter(|_| self.proxy.is_some());
        let proto = forwarded("x-forwarded-proto").unwrap_or_else(|| "http".into());
        let host = forwarded("x-forwarded-host")
            .or_else(|| first("host"))
            .unwrap_or_else(|| format!("localhost:{}", self.port));
        format!("{proto}://{host}")
    }

    /// Whether the public address is fixed by configuration (`SITE_URL`, or Railway's domain)
    /// rather than read from each request's headers.
    pub fn origin_is_fixed(&self) -> bool {
        self.site_url.is_some() || self.railway_domain.is_some()
    }

    /// Refuses configurations that would put a forged `Host` into links people follow: with
    /// accounts, invites, OAuth metadata and share links need `SITE_URL`.
    pub fn check(&self) -> Result<(), String> {
        if !self.origin_is_fixed() && self.auth_mode != AuthMode::Password {
            return Err(
                "SITE_URL is required with AUTH_MODE=accounts or hosted (for example \
                 https://recipes.example.com): invite links, sign-in redirects and the connector's \
                 address are built from it, and without it they'd follow the request's Host header"
                    .into(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::relay_urls;

    #[test]
    fn relay_list_is_trimmed_deduplicated_and_checked() {
        assert_eq!(
            relay_urls(
                " http://pi1.tail.ts.net:8787/, http://100.101.102.103:8787 ,,http://pi1.tail.ts.net:8787,pi2:8787,ftp://x"
            ),
            ["http://pi1.tail.ts.net:8787", "http://100.101.102.103:8787"]
        );
        assert!(relay_urls("").is_empty());
    }
}
