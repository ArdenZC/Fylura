//! A write barrier in the existing AI settings row. The system keyring and
//! SQLite cannot participate in the same transaction. Readers must never
//! combine an old provider origin with a key from an interrupted save.
use super::{
    credential_get, persist_ai_settings_in_transaction, secret_free_settings,
    verify_credential_change, write_credential, AISettings, CredentialStore, Database, DbError,
    AI_SETTINGS_KEY,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub(super) type Slots = BTreeSet<Option<String>>;

// None is the main key. Profile ids are opaque, never credential values.
// apiKeyAction is normally omitted in storage. The tagged recovery action
// also makes a legacy reader reject an interrupted write, not reuse its key.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecoveryAction {
    pending_v1: Slots,
    change_id: String,
}

pub(super) fn decode(json: &str) -> Result<(AISettings, Slots), DbError> {
    let mut value: serde_json::Value = serde_json::from_str(json)?;
    let mut blocked = Slots::new();
    if value
        .get("apiKeyAction")
        .is_some_and(serde_json::Value::is_object)
    {
        let action: RecoveryAction = serde_json::from_value(value["apiKeyAction"].take())?;
        blocked = action.pending_v1;
        if blocked.is_empty()
            || blocked
                .iter()
                .flatten()
                .any(|id| !super::is_valid_profile_id(id))
        {
            return Err(inconsistent());
        }
        value
            .as_object_mut()
            .ok_or_else(inconsistent)?
            .remove("apiKeyAction");
    }
    let settings: AISettings = serde_json::from_value(value)?;
    if !blocked.is_empty() && !settings.api_key.is_empty() {
        return Err(inconsistent());
    }
    // A never-committed new profile has no saved origin. Its id cannot bind
    // an existing secret on Preserve (see validate_preserved_credential_sources).
    // Avoid leaving an invisible, unresolvable entry on unrelated saves.
    blocked.retain(|slot| {
        slot.as_ref().is_none_or(|id| {
            settings
                .custom_profiles
                .iter()
                .any(|profile| profile.id == *id)
        })
    });
    Ok((settings, blocked))
}

pub(super) fn encode(settings: &AISettings, blocked: &Slots) -> Result<String, DbError> {
    let persisted = secret_free_settings(settings);
    if blocked.is_empty() {
        return Ok(serde_json::to_string(&persisted)?);
    }
    let mut value = serde_json::to_value(persisted)?;
    value["apiKeyAction"] = serde_json::to_value(RecoveryAction {
        pending_v1: blocked.clone(),
        change_id: uuid::Uuid::new_v4().to_string(),
    })?;
    Ok(serde_json::to_string(&value)?)
}

fn inconsistent() -> DbError {
    DbError::Validation("ai_provider_profile_credential_consistency_error".into())
}

pub(super) struct Change {
    pub slot: Option<String>,
    pub before: Option<String>,
    pub after: Option<String>,
}

fn check_row(conn: &Connection, expected: Option<&str>) -> Result<(), DbError> {
    let current: Option<String> = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key=?1",
            [AI_SETTINGS_KEY],
            |row| row.get(0),
        )
        .optional()?;
    if current.as_deref() != expected {
        return Err(inconsistent());
    }
    Ok(())
}

fn write_row(conn: &Connection, value: Option<&str>) -> Result<(), DbError> {
    match value {
        Some(json) => conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [AI_SETTINGS_KEY, json],
        )?,
        None => conn.execute("DELETE FROM app_settings WHERE key=?1", [AI_SETTINGS_KEY])?,
    };
    Ok(())
}

pub(super) fn stage(
    conn: &mut Connection,
    original: Option<&str>,
    pending: &str,
) -> Result<(), DbError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check_row(&tx, original)?;
    write_row(&tx, Some(pending))?;
    tx.commit()?;
    Ok(())
}

pub(super) fn commit(
    db: &Database,
    credentials: &impl CredentialStore,
    original: Option<&str>,
    previous: Option<&AISettings>,
    settings: &AISettings,
    mut blocked: Slots,
    changes: &[Change],
) -> Result<(), DbError> {
    let mut conn = if changes.is_empty() {
        db.conn()?
    } else {
        db.journal_conn()?
    };
    if changes.is_empty() {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_row(&tx, original)?;
        persist_ai_settings_in_transaction(&tx, settings, &blocked)?;
        tx.commit()?;
        return Ok(());
    }
    blocked.extend(changes.iter().map(|change| change.slot.clone()));
    let mut interrupted = previous.cloned().unwrap_or_default();
    interrupted.enabled = false;
    let pending = encode(&interrupted, &blocked)?;
    stage(&mut conn, original, &pending)?;
    for change in changes {
        blocked.remove(&change.slot);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check_row(&tx, Some(&pending))?;
    let mut touched = 0;
    let attempt = (|| -> Result<(), DbError> {
        for change in changes {
            let slot = change.slot.as_deref();
            touched += 1;
            write_credential(credentials, slot, change.after.as_deref()).map_err(|_| {
                if slot.is_some() && change.after.is_none() {
                    DbError::Validation("AI provider profile deletion failed.".into())
                } else {
                    inconsistent()
                }
            })?;
            verify_credential_change(
                credentials,
                slot,
                change.after.as_deref(),
                change.before.as_deref(),
            )?;
        }
        persist_ai_settings_in_transaction(&tx, settings, &blocked)?;
        tx.commit()?;
        Ok(())
    })();
    if let Err(error) = attempt {
        // Even a failed write can have reached the keyring. Never lift the
        // barrier until every touched slot has been checked against its
        // pre-save value. A failed rollback leaves the barrier in place.
        let rollback = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_row(&rollback, Some(&pending))?;
        for change in changes[..touched].iter().rev() {
            let slot = change.slot.as_deref();
            if credential_get(credentials, slot)? != change.before {
                write_credential(credentials, slot, change.before.as_deref())
                    .map_err(|_| inconsistent())?;
                if credential_get(credentials, slot)? != change.before {
                    return Err(DbError::Validation(
                        "credential read-back verification failed during recovery, credential remains paused".into(),
                    ));
                }
            }
        }
        write_row(&rollback, original)?;
        rollback.commit()?;
        return Err(error);
    }
    Ok(())
}
