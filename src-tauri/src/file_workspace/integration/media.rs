//! A media element needs a seekable URL. This protocol accepts only an opaque
//! preview tuple issued to the current main window. It has no path input and
//! each response goes through exactly the same range gate as PDF assets.
use super::{
    types::{PreviewAssetRequestDto, PreviewSessionRequest},
    FileWorkspaceRuntime, FileWorkspaceRuntimeOwner,
};
use crate::file_workspace::{preview::PreviewRepresentation, preview_providers::media::is_media};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use tauri::{
    http::{Method, Request, Response, StatusCode},
    Manager, Runtime, UriSchemeContext, UriSchemeResponder,
};
const CHUNK: u64 = 1024 * 1024;

pub fn respond<R: Runtime>(
    ctx: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let app = ctx.app_handle().clone();
    let main = crate::window_auth::is_main_window_label(ctx.webview_label());
    tauri::async_runtime::spawn_blocking(move || {
        let answer = (|| {
            if !main {
                return None;
            }
            let window = app.get_webview_window(crate::window_auth::MAIN_WINDOW_LABEL)?;
            let runtime = app
                .try_state::<FileWorkspaceRuntimeOwner>()?
                .current_if_initialized_for_window(&window)
                .ok()??;
            serve(&runtime, &request)
        })()
        .unwrap_or_else(|| {
            Response::builder()
                .status(StatusCode::NOT_FOUND)
                .body(vec![])
                .unwrap()
        });
        responder.respond(answer);
    });
}

fn decimal(v: &str) -> Option<u64> {
    if v.is_empty() || !v.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    v.parse().ok()
}
fn range(value: &str, len: u64) -> Option<(u64, u64)> {
    let (left, right) = value.strip_prefix("bytes=")?.split_once('-')?;
    let (first, last) = if left.is_empty() {
        let suffix = decimal(right)?;
        if suffix == 0 {
            return None;
        }
        (len.saturating_sub(suffix), len.checked_sub(1)?)
    } else {
        (
            decimal(left)?,
            if right.is_empty() {
                len.checked_sub(1)?
            } else {
                decimal(right)?
            },
        )
    };
    if first >= len || last < first {
        return None;
    }
    Some((
        first,
        last.min(len - 1).min(first.saturating_add(CHUNK - 1)),
    ))
}

pub(super) fn serve(
    runtime: &FileWorkspaceRuntime,
    req: &Request<Vec<u8>>,
) -> Option<Response<Vec<u8>>> {
    if !(req.method() == Method::HEAD || req.method() == Method::GET) || req.uri().query().is_some()
    {
        return None;
    }
    let path = req.uri().path().strip_prefix('/')?;
    if path.len() > 4096 {
        return None;
    }
    let decoded = path.strip_prefix("pcm-");
    let path = decoded.unwrap_or(path);
    let mut binding: PreviewAssetRequestDto =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(path).ok()?).ok()?;
    if binding.offset_bytes.is_some() || binding.max_bytes.is_some() {
        return None;
    }
    let snap = runtime
        .snapshot_preview(PreviewSessionRequest {
            preview_id: binding.preview_id.clone(),
            native_presentation: None,
        })
        .ok()?;
    if !snap.effective_capabilities.can_playback
        || snap.request_id != binding.request_id
        || snap.source_version.as_ref() != Some(&binding.source_version)
    {
        return None;
    }
    let envelope = snap.representation?;
    let PreviewRepresentation::Media {
        asset_token,
        media_type,
        length_bytes: len,
        ..
    } = envelope.representation
    else {
        return None;
    };
    if !envelope.capabilities.can_playback
        || asset_token != binding.asset_token
        || !is_media(&media_type)
        || len == 0
    {
        return None;
    }
    let compatible = if decoded.is_some() && media_type.starts_with("audio/") {
        Some(runtime.compatible_audio(
            &crate::file_workspace::preview_asset::PreviewAssetRequest {
                session_id: binding.preview_id.clone(),
                request_id: binding.request_id.clone(),
                source_version: binding.source_version.clone(),
                asset_token: binding.asset_token.clone(),
            },
        )?)
    } else if decoded.is_some() {
        return None;
    } else {
        None
    };
    let (len, media_type) = if let Some(data) = &compatible {
        (data.len() as u64, "audio/wav".to_string())
    } else {
        (len, media_type)
    };
    let mut response = Response::builder()
        .header("Accept-Ranges", "bytes")
        .header("Content-Type", &media_type)
        .header("Cache-Control", "private, no-store")
        .header("X-Content-Type-Options", "nosniff");
    if req.method() == Method::HEAD {
        return response.header("Content-Length", len).body(Vec::new()).ok();
    }
    let requested = req.headers().get("Range");
    let span = match requested {
        Some(v) => range(v.to_str().ok()?, len),
        None => Some((0, len.min(CHUNK) - 1)),
    };
    let Some((start, end)) = span else {
        return response
            .status(416)
            .header("Content-Range", format!("bytes */{len}"))
            .body(vec![])
            .ok();
    };
    let size = end - start + 1;
    binding.offset_bytes = Some(start);
    binding.max_bytes = Some(size as u32);
    let bytes = if let Some(data) = compatible {
        data.get(start as usize..=end as usize)?.to_vec()
    } else {
        let asset = runtime.request_preview_asset(binding).ok()?;
        if asset.media_type != media_type || asset.bytes.len() as u64 != size {
            return None;
        }
        asset.bytes
    };
    if requested.is_some() || size < len {
        response = response
            .status(206)
            .header("Content-Range", format!("bytes {start}-{end}/{len}"));
    }
    response.header("Content-Length", size).body(bytes).ok()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn range_is_single_and_bounded() {
        assert_eq!(range("bytes=0-1", 100), Some((0, 1)));
        assert_eq!(range("bytes=0-", 1 << 34), Some((0, CHUNK - 1)));
        assert_eq!(range("bytes=-5", 100), Some((95, 99)));
        assert_eq!(range("bytes=90-300", 100), Some((90, 99)));
        for bad in [
            "bytes=100-",
            "bytes=4-2",
            "bytes=-0",
            "bytes=0-2,3-6",
            "bytes=+0-1",
            "bytes=-",
        ] {
            assert_eq!(range(bad, 100), None);
        }
    }
}
