use crate::{
    config::EmailConfig,
    error::{AppError, AppResult},
};
use serde::Serialize;

#[derive(Serialize)]
struct Sender<'a> {
    name: &'a str,
    email: &'a str,
}

#[derive(Serialize)]
struct Recipient<'a> {
    email: &'a str,
}

#[derive(Serialize)]
struct BrevoMessage<'a> {
    sender: Sender<'a>,
    to: [Recipient<'a>; 1],
    subject: &'a str,
    #[serde(rename = "htmlContent")]
    html_content: String,
}

pub async fn send_link(
    config: &EmailConfig,
    to: &str,
    subject: &str,
    message: &str,
    url: &str,
) -> AppResult<()> {
    let html_content = format!(
        "<p>{message}</p><p><a href=\"{url}\">Continue</a></p><p>If you did not request this, you can ignore this email.</p>"
    );
    let body = BrevoMessage {
        sender: Sender {
            name: &config.sender_name,
            email: &config.sender_email,
        },
        to: [Recipient { email: to }],
        subject,
        html_content,
    };

    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| AppError::Internal(e.into()))?
        .post(&config.api_url)
        .header("api-key", &config.api_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| AppError::Internal(e.into()))?
        .error_for_status()
        .map_err(|e| AppError::Internal(e.into()))?;
    Ok(())
}
