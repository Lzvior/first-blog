use crate::build::BuildService;
use crate::config::{Config, ContentConfig};
use crate::friend_status::FriendStatusService;
use crate::friends::FriendService;
use crate::imgbed::ImgbedConfig;
use crate::session::{AuthConfig, LoginLimiter, ProxyConfig};
use reqwest::redirect::Policy;
use reqwest::Client;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::sync::{Mutex, RwLock};

/// 进程共享状态。站点设置只修改 `content`，不会修改进程环境变量。
pub struct AppState {
    pub auth: AuthConfig,
    pub content: RwLock<ContentConfig>,
    pub settings_lock: Mutex<()>,
    pub build: Arc<BuildService>,
    pub friends: Arc<FriendService>,
    pub friend_status: Arc<FriendStatusService>,
    pub http: Client,
    pub imgbed_http: Client,
    pub imgbed: ImgbedConfig,
    pub public_allowed_origin: String,
    pub proxy: ProxyConfig,
    pub login_limiter: StdMutex<LoginLimiter>,
    pub ui_dir: PathBuf,
    pub github_api_base: String,
}

impl AppState {
    pub fn new(config: Config) -> Result<Arc<Self>, reqwest::Error> {
        let http = Client::builder().timeout(Duration::from_secs(30)).build()?;
        // 图床上传不跟随重定向，避免把 Bearer Token 带到第三方地址。
        let imgbed_http = Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(Policy::none())
            .build()?;
        let build = Arc::new(BuildService::new(config.build));
        let friends = Arc::new(FriendService::new(
            config.content.data_root.clone(),
            config.friend_webhook,
            http.clone(),
        ));
        let friend_status = Arc::new(FriendStatusService::new(
            http.clone(),
            config.github_api_base.clone(),
        ));
        Ok(Arc::new(Self {
            auth: config.auth,
            content: RwLock::new(config.content),
            settings_lock: Mutex::new(()),
            build,
            friends,
            friend_status,
            http,
            imgbed_http,
            imgbed: config.imgbed,
            public_allowed_origin: config.public_allowed_origin,
            proxy: config.proxy,
            login_limiter: StdMutex::new(LoginLimiter::default()),
            ui_dir: config.ui_dir,
            github_api_base: config.github_api_base,
        }))
    }
}
