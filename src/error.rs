use serde::Serialize;
use std::path::Path;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Serialize)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Box<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hresult: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub debug_messages: Vec<String>,
}

impl Error {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            part_id: None,
            details: None,
            hresult: None,
            debug_messages: Vec::new(),
        }
    }

    pub fn part(mut self, id: &str) -> Self {
        self.part_id = Some(id.into());
        self
    }

    pub fn details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(Box::new(details));
        self
    }

    pub fn file(path: &Path, err: impl std::fmt::Display) -> Self {
        Self::new("io", format!("{}: {err}", path.display()))
    }
}
