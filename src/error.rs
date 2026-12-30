use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("{0}")]
    Message(String),

    #[error("configuration error: {0}")]
    Config(String),

    #[error("guardrail blocked this operation: {0}")]
    Guardrail(String),

    #[error("Nextcloud request failed: {0}")]
    Nextcloud(String),

    #[error("the Nextcloud Notes app does not appear to be installed on this instance")]
    NotesUnavailable,

    #[error("calendars are unavailable on this Nextcloud instance")]
    CalendarsUnavailable,

    #[error("contacts are unavailable on this Nextcloud instance")]
    ContactsUnavailable,

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Http(#[from] reqwest::Error),

    #[error(transparent)]
    Json(#[from] serde_json::Error),

    #[error(transparent)]
    Xml(#[from] quick_xml::Error),

    #[error(transparent)]
    Url(#[from] url::ParseError),
}

impl AppError {
    pub fn msg(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }

    pub fn nextcloud(message: impl Into<String>) -> Self {
        Self::Nextcloud(message.into())
    }

    pub fn guardrail(message: impl Into<String>) -> Self {
        Self::Guardrail(message.into())
    }
}

pub type Result<T> = std::result::Result<T, AppError>;
