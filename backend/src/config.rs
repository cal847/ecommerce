use anyhow::Context;

#[derive(Clone)]
pub struct Config {
    pub database_url: String,
    pub port: u16,
    pub jwt_secret: String,
    pub google_client_id: String,
    pub access_ttl_secs: i64,
    pub cors_origins: Vec<String>,
    pub mpesa: MpesaConfig,
    pub email: EmailConfig,
}

#[derive(Clone)]
pub struct EmailConfig {
    pub api_key: String,
    pub api_url: String,
    pub sender_email: String,
    pub sender_name: String,
    pub app_base_url: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MpesaEnv {
    Sandbox,
    Production,
}

#[derive(Clone)]
pub struct MpesaConfig {
    pub env: MpesaEnv,
    pub consumer_key: String,
    pub consumer_secret: String,
    pub passkey: String,
    pub callback_base_url: String,
    pub callback_secret: String,
}

fn required(key: &str) -> anyhow::Result<String> {
    std::env::var(key).with_context(|| format!("{key} is not set"))
}

impl MpesaConfig {
    pub fn from_env() -> anyhow::Result<Self> {
        let env = match std::env::var("MPESA_ENV")
            .unwrap_or_else(|_| "sandbox".into())
            .as_str()
        {
            "sandbox" => MpesaEnv::Sandbox,
            "production" => MpesaEnv::Production,
            other => anyhow::bail!("MPESA_ENV must be 'sandbox' or 'production', got '{other}'"),
        };
        let callback_base_url = required("MPESA_CALLBACK_BASE_URL")?;
        anyhow::ensure!(
            callback_base_url.starts_with("https://"),
            "MPESA_CALLBACK_BASE_URL must be a public https URL"
        );
        let callback_secret = required("MPESA_CALLBACK_SECRET")?;
        anyhow::ensure!(
            callback_secret.len() >= 32
                && callback_secret
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "MPESA_CALLBACK_SECRET must be 32+ URL-safe characters (letters, digits, - or _)"
        );
        Ok(Self {
            env,
            consumer_key: required("MPESA_CONSUMER_KEY")?,
            consumer_secret: required("MPESA_CONSUMER_SECRET")?,
            passkey: required("MPESA_PASSKEY")?,
            callback_base_url,
            callback_secret,
        })
    }
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let jwt_secret = std::env::var("JWT_SECRET")?;
        anyhow::ensure!(
            jwt_secret.len() >= 32,
            "JWT_SECRET must be at least 32 chars"
        );
        let provider = std::env::var("EMAIL_PROVIDER").unwrap_or_else(|_| "brevo".into());
        anyhow::ensure!(provider == "brevo", "EMAIL_PROVIDER must be 'brevo'");
        let app_base_url = required("APP_BASE_URL")?;
        anyhow::ensure!(
            app_base_url.starts_with("https://") || app_base_url.starts_with("http://localhost"),
            "APP_BASE_URL must use https (http://localhost is allowed for development)"
        );
        Ok(Self {
            database_url: std::env::var("DATABASE_URL")?,
            port: std::env::var("PORT")
                .unwrap_or_else(|_| "8080".into())
                .parse()
                .context("PORT must be a valid number")?,
            jwt_secret,
            cors_origins: std::env::var("CORS_ORIGINS")
                .unwrap_or_else(|_| "http://localhost:3000".to_string())
                .split(',')
                .map(|origin| origin.trim().to_string())
                .collect(),
            google_client_id: std::env::var("GOOGLE_CLIENT_ID").unwrap_or_default(),
            access_ttl_secs: 15 * 60,
            mpesa: MpesaConfig::from_env()?,
            email: EmailConfig {
                api_key: required("BREVO_API_KEY")?,
                api_url: std::env::var("BREVO_API_URL")
                    .unwrap_or_else(|_| "https://api.brevo.com/v3/smtp/email".into()),
                sender_email: required("BREVO_SENDER_EMAIL")?,
                sender_name: required("BREVO_SENDER_NAME")?,
                app_base_url: app_base_url.trim_end_matches('/').to_string(),
            },
        })
    }
}
