//! Clipboard export/reuse of the existing Transfer ticket registry.
use super::*;

impl FileWorkspaceRuntime {
    /// Revalidate an already matched native clipboard generation and its
    /// original ticket IDs. A path match alone never establishes ownership.
    pub(crate) fn clipboard_owned_tickets(
        &self,
        ids: &[String],
        paths: &[String],
    ) -> Result<Option<Vec<TransferTicket>>, String> {
        if ids.is_empty() {
            return Ok(None);
        }
        let tickets = {
            let state = self
                .inner
                .transfers
                .lock()
                .map_err(|_| "transfer_state_unavailable")?;
            let Some(tickets) = ids
                .iter()
                .map(|id| state.sources.get(id).map(|source| source.ticket.clone()))
                .collect::<Option<Vec<_>>>()
            else {
                return Ok(None);
            };
            tickets
        };
        let originals = self.clipboard_transfer_paths(ids)?;
        if originals.len() != paths.len() || originals.len() != tickets.len() {
            return Ok(None);
        }
        #[cfg(windows)]
        for (ticket, actual) in tickets.iter().zip(paths) {
            use crate::path_identity::shell_clipboard_path;
            if shell_clipboard_path(&ticket.path)?.to_lowercase()
                != shell_clipboard_path(actual)?.to_lowercase()
            {
                return Ok(None);
            }
            // The same case-folded name can address two distinct objects.
            let observed = file_namespace_fingerprint(Path::new(actual))?;
            let state = self
                .inner
                .transfers
                .lock()
                .map_err(|_| "transfer_state_unavailable")?;
            if observed.platform_volume_id.is_none()
                || observed.platform_file_id.is_none()
                || !state
                    .sources
                    .get(&ticket.id)
                    .is_some_and(|s| s.identity == observed)
            {
                return Err("transfer_source_changed".into());
            }
        }
        #[cfg(not(windows))]
        if originals.iter().collect::<HashSet<_>>() != paths.iter().collect::<HashSet<_>>() {
            return Ok(None);
        }
        Ok(Some(tickets))
    }

    /// Export only live tickets after namespace identity revalidation. No
    /// transfer registry lock is held across filesystem or clipboard work.
    pub(crate) fn clipboard_transfer_paths(&self, ids: &[String]) -> Result<Vec<String>, String> {
        self.ensure_live()?;
        let sources = {
            let state = self
                .inner
                .transfers
                .lock()
                .map_err(|_| "transfer_state_unavailable")?;
            ids.iter()
                .map(|id| {
                    state
                        .sources
                        .get(id)
                        .cloned()
                        .ok_or_else(|| "transfer_ticket_expired".to_string())
                })
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut paths = Vec::new();
        for source in sources {
            if file_namespace_fingerprint(Path::new(&source.ticket.path))? != source.identity {
                return Err("transfer_source_changed".into());
            }
            #[cfg(windows)]
            {
                let display = crate::path_identity::shell_clipboard_path(&source.ticket.path)?;
                if source.identity.platform_file_id.is_none()
                    || source.identity.platform_volume_id.is_none()
                    || file_namespace_fingerprint(Path::new(&display))? != source.identity
                {
                    return Err("transfer_source_changed".into());
                }
            }
            if !paths.contains(&source.ticket.path) {
                paths.push(source.ticket.path);
            }
        }
        Ok(paths)
    }
}
