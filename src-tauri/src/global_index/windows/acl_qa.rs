//! Disposable v6 transport qualification. Runs inside the exact installed
//! candidate under each ordinary account. No fallback or renderer projection.
use super::service::{
    call_index_service_stream, visibility::readable_size, IndexServiceCommand, IndexServiceEvent,
    IndexServiceRequest,
};
use crate::db::Database;
use crate::global_index::commands::revalidated_global_entry;
use crate::global_index::models::{
    GlobalEntryInput, GlobalVolume, PROVIDER_WINDOWS_MFT_USN, SCOPE_AUTHORIZATION_AUTHORIZED,
};
use std::{
    error::Error,
    fs::{self, File},
    io::ErrorKind,
    path::Path,
    time::Instant,
};

pub fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    let [root, phase] = args else {
        return Err("expected task directory and ACL phase".into());
    };
    let root = Path::new(root);
    let (owner, peer, revocable) = match phase.as_str() {
        "first" => ("alpha", "bravo", true),
        "second" => ("bravo", "alpha", false),
        "revoked" => ("alpha", "bravo", false),
        _ => return Err("unknown ACL phase".into()),
    };
    if !root.is_absolute()
        || !root
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("fylura-acl-"))
    {
        return Err("expected disposable ACL fixture".into());
    }
    // Only read the exact source that the existing QA profile previously
    // authorized. Never synthesize a grant or select another local disk.
    eprintln!("ACL QA: checking VHD descriptor");
    let source: GlobalVolume =
        serde_json::from_slice(&fs::read(root.join("authorized-source.json"))?)?;
    if !source.enabled
        || source.scope_authorization_state != SCOPE_AUTHORIZATION_AUTHORIZED
        || source.provider != PROVIDER_WINDOWS_MFT_USN
        || source.drive_kind != "fixed"
        || !source.filesystem_type.eq_ignore_ascii_case("NTFS")
        || root.parent() != Some(Path::new(&source.mount_path).join("fixtures").as_path())
        || !super::volumes::source_identity_current(&source)
    {
        return Err("ACL fixture source identity mismatch".into());
    }
    let mine = format!("private-{owner}.txt");
    let forbidden = format!("private-{peer}.txt");
    let changed = "revocable.txt";
    eprintln!("ACL QA: checking direct file permissions");
    let expected_size = File::open(root.join(&mine))?.metadata()?.len() as i64;
    for (name, expected) in [(forbidden.as_str(), false), (changed, revocable)] {
        match File::open(root.join(name)) {
            Ok(_) if expected => {}
            Err(e) if !expected && e.kind() == ErrorKind::PermissionDenied => {}
            _ => return Err("ACL fixture does not enforce the expected access matrix".into()),
        }
    }
    let source_id = source.id.clone();
    let request = IndexServiceRequest::new(
        IndexServiceCommand::StartInitialIndex {
            source_id: source_id.clone(),
        },
        Some(source.clone()),
    );
    let start = Instant::now();
    let mut count = 0;
    let mut own = None;
    let mut captured = None;
    let leaked = |json: &str| {
        let text = json.to_ascii_lowercase();
        text.contains(&forbidden) || (!revocable && text.contains(changed))
    };
    eprintln!("ACL QA: reading service stream");
    let response = call_index_service_stream(&request, |_, event| {
        // Include diagnostics and non-entry events, not just displayed hits.
        if leaked(&serde_json::to_string(&event).map_err(|e| e.to_string())?) {
            return Err("unreadable fixture name disclosed by service event".into());
        }
        if let IndexServiceEvent::Entries { entries } = event {
            for entry in entries {
                count += 1;
                if entry.volume_id != source_id {
                    return Err("unexpected ACL qualification volume".into());
                }
                if entry.name == mine && Path::new(&entry.path) == root.join(&mine) {
                    if entry.size != expected_size || own.is_some() {
                        return Err("incorrect or duplicate ordinary-user row".into());
                    }
                    own = Some(entry);
                } else if entry.name == changed && Path::new(&entry.path) == root.join(changed) {
                    if captured.is_some() {
                        return Err("duplicate revocation fixture row".into());
                    }
                    captured = Some(entry);
                }
            }
        }
        Ok(())
    })?;
    let saw_revocable = captured.is_some();
    let stream_us = start.elapsed().as_micros();
    eprintln!(
        "ACL QA: ok={} status={:?} code={:?} rows={} own={} revocable={}",
        response.ok,
        response.status,
        response.error_code,
        count,
        own.is_some(),
        saw_revocable
    );
    if !response.ok
        || response.status.as_deref() != Some("ready")
        || leaked(&serde_json::to_string(&response)?)
        || saw_revocable != revocable
    {
        return Err("v6 response did not match ordinary-user access".into());
    }
    let own = own.ok_or("ordinary user's readable file missing")?;
    // Warm-path cost of the same handle, ACL, file-ID and volume-ID check
    // performed by interactive results, separate from service enumeration.
    let mut samples = Vec::with_capacity(32);
    for _ in 0..32 {
        let started = Instant::now();
        let size = readable_size(&own.path, &own.volume_id, &own.platform_file_id, false);
        samples.push(started.elapsed().as_nanos());
        if size != Some(expected_size) {
            return Err("interactive identity validation failed".into());
        }
    }
    // Retain a readable positive control while substituting an obsolete
    // volume binding. A matching path and file ID alone cannot grant access.
    let stale_volume = super::volumes::source_id("qa-detached-volume");
    if stale_volume == own.volume_id
        || readable_size(&own.path, &stale_volume, &own.platform_file_id, false).is_some()
    {
        return Err("stale volume binding admitted".into());
    }
    let mut cached_query_ns = Vec::new();
    let cached_access = if owner == "alpha" {
        Some(check_cached_access(
            root,
            &source,
            &own,
            captured.as_ref(),
            &mut cached_query_ns,
        )?)
    } else {
        None
    };
    eprintln!("ACL QA: writing verified measurements");
    let report = File::create_new(root.join(owner).join(format!("{phase}.json")))?;
    serde_json::to_writer(
        report,
        &serde_json::json!({
            "phase":phase, "protocol":response.protocol_version, "visibleRows":count,
            "ownRowVerified":true, "peerDenied":true,"revocableVisible":saw_revocable,
            "staleVolumeDenied":true, "cachedQueryAndGuardNs":cached_query_ns,
            "cachedAccess":cached_access, "streamUs":stream_us, "warmIdentityCheckNs":samples
        }),
    )?;
    Ok(())
}

// Keep the original service rows in Alpha's disposable directory across
// processes. Never refresh this database from the post-revocation stream.
fn check_cached_access(
    root: &Path,
    source: &GlobalVolume,
    own: &GlobalEntryInput,
    captured: Option<&GlobalEntryInput>,
    timings: &mut Vec<u128>,
) -> Result<bool, Box<dyn Error>> {
    let path = root.join("alpha").join("cached.sqlite3");
    if captured.is_some() {
        File::create_new(&path)?;
    } else if !path.is_file() {
        return Err("missing pre-revocation catalog".into());
    }
    let db = Database::open(path)?;
    if let Some(row) = captured {
        db.upsert_global_volume(source)?;
        db.upsert_global_entries_batch(&[own.clone(), row.clone()])?;
    }
    // Require a live positive control, not merely a catalog-wide rejection.
    revalidated_global_entry(&db, &own.entry_id())?;
    // Exclude startup and activation. Time the same retained SQLite query
    // and handle guard on both sides of revocation, including the cold read.
    for _ in 0..16 {
        let start = Instant::now();
        let candidates = db.search_global_entries("revocable", 2, 0)?;
        let [candidate] = candidates.as_slice() else {
            return Err("retained query no longer has exactly one candidate".into());
        };
        let admitted = readable_size(
            &candidate.path,
            &candidate.volume_id,
            &candidate.platform_file_id,
            false,
        );
        timings.push(start.elapsed().as_nanos());
        if admitted != captured.map(|entry| entry.size) {
            return Err("retained visibility changed during query".into());
        }
    }
    let rows = db.search_global_entries("revocable", 2, 0)?;
    let [row] = rows.as_slice() else {
        return Err("expected one retained repository candidate".into());
    };
    if row.volume_id != source.id
        || row.source_provider != PROVIDER_WINDOWS_MFT_USN
        || Path::new(&row.path) != root.join("revocable.txt")
        || row.is_directory
    {
        return Err("unexpected cached candidate".into());
    }
    // Exercise the search page's live guard and the shared Open/Reveal
    // revalidation without launching an application or disclosing a path.
    let size = readable_size(&row.path, &row.volume_id, &row.platform_file_id, false);
    let activation = revalidated_global_entry(&db, &row.id);
    match captured {
        Some(entry)
            if row.id == entry.entry_id() && size == Some(entry.size) && activation.is_ok() =>
        {
            Ok(true)
        }
        None if size.is_none()
            && matches!(
                activation.as_ref().err().map(String::as_str),
                Some("global_search_result_unreadable" | "global_search_result_identity_changed")
            ) =>
        {
            Ok(false)
        }
        _ => Err("cached search or activation access mismatch".into()),
    }
}
