use tauri::{Runtime, WebviewWindow};

pub const MAIN_WINDOW_LABEL: &str = "main";
pub const SEARCH_WINDOW_LABEL: &str = "search";

pub fn require_main_window<R: Runtime>(window: &WebviewWindow<R>) -> Result<(), String> {
    require_main_window_label(window.label())
}

pub fn require_main_window_label(label: &str) -> Result<(), String> {
    if label == MAIN_WINDOW_LABEL {
        Ok(())
    } else {
        Err("main_window_required".to_string())
    }
}

pub fn is_main_window_label(label: &str) -> bool {
    label == MAIN_WINDOW_LABEL
}

// Defense in depth for every application command, including read-only
// commands with credentials, traces or filesystem access. Tauri capability
// checks still apply independently, as do command-specific window checks.
const SEARCH_COMMANDS: &[&str] = &[
    "get_settings",
    "search_global_entries",
    "open_global_search_result",
    "reveal_global_search_result",
    "get_runtime_capabilities",
    "activate_search_result",
    "get_search_window_state",
    "search_window_ready",
    "resize_search_window",
    "hide_search_window_command",
];

fn authorize_command(label: &str, command: &str) -> Result<(), String> {
    if label == SEARCH_WINDOW_LABEL && SEARCH_COMMANDS.contains(&command) {
        return Ok(());
    }
    require_main_window_label(label)
}

pub fn guarded_handler<R: Runtime>(
    dispatch: impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
    move |invoke| {
        if let Err(error) = authorize_command(
            invoke.message.webview_ref().label(),
            invoke.message.command(),
        ) {
            invoke.resolver.reject(error);
            return true;
        }
        dispatch(invoke)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_main_window_can_mutate_state() {
        assert!(require_main_window_label("main").is_ok());
        assert!(require_main_window_label("search").is_err());
    }

    #[test]
    fn search_only_dispatches_explicit_shared_and_window_commands() {
        let capability: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/search.json")).unwrap();
        let mut allowed = capability["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|permission| permission.as_str()?.strip_prefix("allow-"))
            .map(|name| name.replace('-', "_"))
            .collect::<Vec<_>>();
        allowed.sort();
        let mut commands = SEARCH_COMMANDS.to_vec();
        commands.sort();
        assert_eq!(allowed, commands);
        for command in SEARCH_COMMANDS {
            assert!(authorize_command("search", command).is_ok());
            assert!(authorize_command("preview", command).is_err());
        }
        for command in [
            "test_ai_provider_connection",
            "list_ai_models",
            "list_ai_request_traces",
            "export_ai_request_traces",
            "preview_restore_cleanup_trash",
            "get_operation_previews_for_scope",
            "install_app_update",
            "future_command",
        ] {
            assert!(authorize_command("main", command).is_ok());
            assert!(authorize_command("search", command).is_err());
        }
    }
}
