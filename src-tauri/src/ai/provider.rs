use std::{error::Error, fmt, io::Read};

use super::schema::{AIChatRequest, AIConnectionTestResult, AIModelInfo};

pub(super) const MAX_CATALOG_BYTES: usize = 8 * 1024 * 1024;
pub(super) const MAX_CATALOG_MODELS: usize = 4096;
pub(super) const MAX_CHAT_BYTES: usize = 2 * 1024 * 1024;

/// The managed worker runs the nonblocking first poll once, while its
/// authorization snapshot is current. Denying the call never starts HTTP.
pub type ChatDispatch<'a> = dyn Fn(&mut dyn FnMut()) -> bool + 'a;

pub(super) struct ChatResponse(reqwest::Response);

impl ChatResponse {
    pub(super) fn status(&self) -> reqwest::StatusCode {
        self.0.status()
    }

    pub(super) fn read_json(self, cancelled: &dyn Fn() -> bool) -> Result<String, AIProviderError> {
        let mut response = self.0;
        check_json_headers(
            response.content_length(),
            response.headers(),
            response.status(),
            MAX_CHAT_BYTES,
        )?;
        tauri::async_runtime::block_on(async {
            let mut bytes = Vec::new();
            while let Some(chunk) = wait_for_managed_io(response.chunk(), cancelled)
                .await?
                .map_err(|_| AIProviderError::new("Could not read the AI response."))?
            {
                if chunk.len() > MAX_CHAT_BYTES - bytes.len() {
                    return Err(AIProviderError::new("AI response exceeds the byte limit."));
                }
                bytes.extend_from_slice(&chunk);
            }
            String::from_utf8(bytes)
                .map_err(|_| AIProviderError::new("AI response is not valid UTF-8."))
        })
    }
}

// A stalled server may never send another byte. Poll the worker's stop
// signal even in that case, without restarting the HTTP future or extending
// its own absolute deadline. Dropping the pending future cancels local I/O.
async fn wait_for_managed_io<F: std::future::Future>(
    operation: F,
    cancelled: &dyn Fn() -> bool,
) -> Result<F::Output, AIProviderError> {
    let mut operation = std::pin::pin!(operation);
    loop {
        if cancelled() {
            return Err(AIProviderError::new("AI request cancelled."));
        }
        if let Ok(result) =
            tokio::time::timeout(std::time::Duration::from_millis(50), operation.as_mut()).await
        {
            return Ok(result);
        }
    }
}

pub(super) fn send_chat_http(
    builder: reqwest::blocking::RequestBuilder,
    dispatch: Option<&ChatDispatch<'_>>,
    cancelled: &dyn Fn() -> bool,
) -> Result<ChatResponse, AIProviderError> {
    use std::{
        future::{poll_fn, Future},
        task::Poll,
    };

    let error = |e: reqwest::Error| AIProviderError::new(e.without_url().to_string());
    // All chat calls, including one-off requests, must be interruptible even
    // before the server returns its first byte. Never retry an authorized POST.
    let direct = |submit: &mut dyn FnMut()| {
        if cancelled() {
            return false;
        }
        submit();
        true
    };
    let dispatch = dispatch.unwrap_or(&direct);

    // Reuse the provider's final URL, authentication, serialized JSON and
    // deadline. A blocking send cannot release the admission guard until the
    // server replies. Drive just the submission on the existing async runtime.
    let prepared = builder.build().map_err(error)?;
    let body = prepared
        .body()
        .and_then(|body| body.as_bytes())
        .ok_or_else(|| AIProviderError::new("Managed AI requires a buffered JSON request."))?;
    let timeout = prepared
        .timeout()
        .copied()
        .ok_or_else(|| AIProviderError::new("Managed AI requires a request deadline."))?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(timeout)
        .build()
        .map_err(error)?;
    let request = client
        .request(prepared.method().clone(), prepared.url().clone())
        .headers(prepared.headers().clone())
        .body(body.to_owned())
        .build()
        .map_err(error)?;
    let response = tauri::async_runtime::block_on(async {
        let mut pending = std::pin::pin!(async { client.execute(request).await });
        let first = poll_fn(|cx| {
            let mut submitted = None;
            let allowed = dispatch(&mut || submitted = Some(pending.as_mut().poll(cx)));
            Poll::Ready(if allowed { submitted } else { None })
        })
        .await
        .ok_or_else(|| AIProviderError::new("Managed AI authorization changed."))?;
        // No SQLite connection or credential guard survives into this wait.
        match first {
            Poll::Pending => wait_for_managed_io(pending, cancelled).await?,
            Poll::Ready(result) => result,
        }
        .map_err(error)
    })?;
    Ok(ChatResponse(response))
}

pub(super) fn read_json_response(
    response: reqwest::blocking::Response,
    limit: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, AIProviderError> {
    check_json_headers(
        response.content_length(),
        response.headers(),
        response.status(),
        limit,
    )?;
    read_bounded_utf8(response, limit, cancelled)
}

fn check_json_headers(
    length: Option<u64>,
    headers: &reqwest::header::HeaderMap,
    status: reqwest::StatusCode,
    limit: usize,
) -> Result<(), AIProviderError> {
    if length.is_some_and(|size| size > limit as u64) {
        return Err(AIProviderError::new("AI response exceeds the byte limit."));
    }
    let mime = headers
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
            status.as_u16()
        )));
    }
    Ok(())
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
        self.chat_json_with_dispatch(request, cancelled, None)
    }
    fn chat_json_with_dispatch(
        &self,
        request: AIChatRequest,
        cancelled: &dyn Fn() -> bool,
        dispatch: Option<&ChatDispatch<'_>>,
    ) -> Result<String, AIProviderError> {
        if dispatch.is_some() {
            return Err(AIProviderError::new(
                "Provider does not support guarded dispatch.",
            ));
        }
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
    fn one_off_http_can_cancel_before_server_headers() {
        use std::{
            net::TcpListener,
            sync::atomic::{AtomicBool, Ordering},
            time::{Duration, Instant},
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let request = reqwest::blocking::Client::new()
            .post(format!("http://{}", listener.local_addr().unwrap()))
            .timeout(Duration::from_secs(8))
            .body("synthetic");
        let cancelled = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            let signal = &cancelled;
            scope.spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(4)))
                    .unwrap();
                assert_ne!(socket.read(&mut [0; 512]).unwrap(), 0);
                signal.store(true, Ordering::Release);
                let _ = rx.recv_timeout(Duration::from_secs(4));
            });
            let start = Instant::now();
            let result = send_chat_http(request, None, &|| cancelled.load(Ordering::Acquire));
            drop(tx);
            assert!(matches!(result,Err(e) if e.to_string().contains("cancelled")));
            assert!(start.elapsed() < Duration::from_secs(3));
        });
    }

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
