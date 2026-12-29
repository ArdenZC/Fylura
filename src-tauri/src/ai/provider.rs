use std::{error::Error, fmt, io::Read};

use super::schema::{AIChatRequest, AIConnectionTestResult, AIModelInfo};

pub(super) const MAX_CATALOG_BYTES: usize = 8 * 1024 * 1024;
pub(super) const MAX_CATALOG_MODELS: usize = 4096;
pub(super) const MAX_CHAT_BYTES: usize = 2 * 1024 * 1024;

pub(super) fn read_json_response(
    response: reqwest::blocking::Response,
    limit: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, AIProviderError> {
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err(AIProviderError::new("AI response exceeds the byte limit."));
    }
    let mime = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if mime != "application/json" && !(mime.starts_with("application/") && mime.ends_with("+json"))
    {
        return Err(AIProviderError::new(format!(
            "AI provider returned HTTP {} without a JSON content type.",
            response.status().as_u16()
        )));
    }
    read_bounded_utf8(response, limit, cancelled)
}

fn read_bounded_utf8(
    mut reader: impl Read,
    limit: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, AIProviderError> {
    // Content-Length is optional and untrusted. Check every chunk, including
    // the final byte of an unknown-length or chunked response.
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 16 * 1024];
    loop {
        if cancelled() {
            return Err(AIProviderError::new("AI request cancelled."));
        }
        let remaining = chunk.len().min(limit - bytes.len() + 1);
        let count = reader
            .read(&mut chunk[..remaining])
            .map_err(|_| AIProviderError::new("Could not read the AI response."))?;
        if count == 0 {
            break;
        }
        if count > limit - bytes.len() {
            return Err(AIProviderError::new("AI response exceeds the byte limit."));
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
    String::from_utf8(bytes).map_err(|_| AIProviderError::new("AI response is not valid UTF-8."))
}

pub trait AIProvider: Send + Sync {
    fn chat_json(&self, request: AIChatRequest) -> Result<String, AIProviderError>;
    fn chat_json_with_cancellation(
        &self,
        request: AIChatRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<String, AIProviderError> {
        if cancelled() {
            return Err(AIProviderError::new("AI request cancelled."));
        }
        self.chat_json(request)
    }
    fn test_connection(&self) -> Result<AIConnectionTestResult, AIProviderError>;

    fn discover_models(&self) -> Result<Vec<AIModelInfo>, AIProviderError> {
        Err(AIProviderError::new(
            "This AI provider does not support model discovery.",
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AIProviderError {
    message: String,
}

impl AIProviderError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for AIProviderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for AIProviderError {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn bounded_response_rejects_oversized_invalid_and_cancelled_reads_without_echo() {
        let mut reader = std::io::Cursor::new(b"sensitive-response");
        let error = read_bounded_utf8(&mut reader, 10, &|| false).unwrap_err();
        assert_eq!(reader.position(), 11);
        assert!(!error.to_string().contains("sensitive"));
        assert_eq!(
            read_bounded_utf8("中".as_bytes(), 3, &|| false).unwrap(),
            "中"
        );
        assert!(read_bounded_utf8(&[0xff][..], 1, &|| false).is_err());
        let mut reader = std::io::repeat(0);
        let calls = Cell::new(0);
        let cancelled = || {
            calls.set(calls.get() + 1);
            calls.get() == 2
        };
        let error = read_bounded_utf8(&mut reader, MAX_CHAT_BYTES, &cancelled).unwrap_err();
        assert_eq!(calls.get(), 2);
        assert!(error.to_string().contains("cancelled"));
    }
}
