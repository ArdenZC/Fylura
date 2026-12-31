use super::associations::{changes, routes, status, Entry, Route, Snapshot, Value};
use super::FileManagerStatus;
use std::io;
use std::path::Path;
use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use winreg::{
    enums::*,
    transaction::Transaction,
    types::{FromRegValue, ToRegValue},
    RegKey, RegValue,
};

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Fylura";

fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        other => other.map(Some),
    }
}

// Debug builds, portable copies and stale installations must never register
// a path which our normal uninstaller cannot restore.
fn installed_exe() -> io::Result<Option<String>> {
    let Some(key) = optional(
        RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(UNINSTALL, KEY_READ | KEY_WOW64_64KEY),
    )?
    else {
        return Ok(None);
    };
    let location: String = key.get_value("InstallLocation")?;
    let name: String = key.get_value("MainBinaryName")?;
    let path = Path::new(location.trim_matches('"')).join("fylura.exe");
    let Some(exe) = path.to_str() else {
        return Ok(None);
    };
    let current = std::env::current_exe()?;
    let Some(actual) = current.to_str() else {
        return Ok(None);
    };
    if !name.eq_ignore_ascii_case("fylura.exe")
        || !actual.eq_ignore_ascii_case(exe)
        || !path.is_absolute()
        || exe.contains(['%', '"'])
    {
        return Ok(None);
    }
    Ok(Some(exe.to_owned()))
}

fn read(key: &str, name: &str, transaction: Option<&Transaction>) -> io::Result<Option<RegValue>> {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    let raw = match transaction {
        Some(tx) => root.open_subkey_transacted_with_flags(key, tx, KEY_READ | KEY_WOW64_64KEY),
        None => root.open_subkey_with_flags(key, KEY_READ | KEY_WOW64_64KEY),
    };
    let Some(key) = optional(raw)? else {
        return Ok(None);
    };
    optional(key.get_raw_value(name))
}

// Require an exact REG_SZ encoding and exact argument template. Installation
// paths are already compared without ASCII case in installed_exe().
fn matches_entry(raw: &RegValue, expected: &str) -> bool {
    if *raw == expected.to_reg_value() {
        return true;
    }
    let Some((path, suffix)) = expected.strip_prefix('"').and_then(|s| s.split_once('"')) else {
        return false;
    };
    let Ok(actual) = String::from_reg_value(raw) else {
        return false;
    };
    actual.to_reg_value() == *raw
        && actual
            .strip_prefix('"')
            .and_then(|s| s.split_once('"'))
            .is_some_and(|(other, args)| path.eq_ignore_ascii_case(other) && suffix == args)
}

fn inspect(routes: &[Route; 3], transaction: Option<&Transaction>) -> io::Result<Vec<Snapshot>> {
    let inspect_entry = |e: &Entry| -> io::Result<Value> {
        Ok(match read(&e.key, e.name, transaction)? {
            None => Value::Missing,
            Some(raw) if matches_entry(&raw, &e.value) => Value::Exact,
            Some(_) => Value::Foreign,
        })
    };
    routes
        .iter()
        .map(|route| {
            Ok(Snapshot {
                command: inspect_entry(&route.command)?,
                selector: inspect_entry(&route.selector)?,
                other_handler: route.selector.name.is_empty()
                    && read(&route.command.key, "DelegateExecute", transaction)?.is_some(),
            })
        })
        .collect()
}

// A leftover empty per-user class can shadow the system handler. Prune only
// empty verb/class keys that we just removed a matching command from.
fn prune(root: &RegKey, tx: &Transaction, route: &Route) -> io::Result<()> {
    let mut path = route.command.key.as_str();
    let depth = if route.selector.name.is_empty() { 2 } else { 4 };
    for _ in 0..depth {
        let meta = root
            .open_subkey_transacted_with_flags(path, tx, KEY_READ | KEY_WOW64_64KEY)?
            .query_info()?;
        if meta.values != 0 || meta.sub_keys != 0 {
            break;
        }
        root.delete_subkey_transacted_with_flags(path, tx, KEY_WOW64_64KEY)?;
        let Some((parent, _)) = path.rsplit_once('\\') else {
            break;
        };
        path = parent;
    }
    Ok(())
}

pub(super) fn integration(change: Option<bool>) -> io::Result<FileManagerStatus> {
    let Some(exe) = installed_exe()? else {
        return Ok(FileManagerStatus::Unavailable);
    };
    let routes = routes(&exe);
    if let Some(enable) = change {
        let tx = Transaction::new()?;
        let before = inspect(&routes, Some(&tx))?;
        let plan = changes(&routes, &before, enable);
        if plan.is_empty() {
            return Ok(status(&routes, &before));
        }
        let root = RegKey::predef(HKEY_CURRENT_USER);
        for entry in plan {
            let flags = KEY_SET_VALUE | KEY_WOW64_64KEY;
            if enable {
                let (key, _) = root.create_subkey_transacted_with_flags(&entry.key, &tx, flags)?;
                key.set_value(entry.name, &entry.value)?;
            } else {
                let key = root.open_subkey_transacted_with_flags(&entry.key, &tx, flags)?;
                key.delete_value(entry.name)?;
            }
        }
        // Verify the values before pruning. Reopening a key marked for
        // deletion in a transaction can return ERROR_KEY_DELETED.
        let after = inspect(&routes, Some(&tx))?;
        if (enable && status(&routes, &after) != FileManagerStatus::Enabled)
            || (!enable && !changes(&routes, &after, false).is_empty())
        {
            return Err(io::Error::other("association_verification_failed"));
        }
        if !enable {
            for (route, snapshot) in routes.iter().zip(&before) {
                if snapshot.owns_command() {
                    prune(&root, &tx, route)?;
                }
            }
        }
        tx.commit()?;
        // SAFETY: SHCNE_ASSOCCHANGED requires two null item pointers.
        unsafe {
            SHChangeNotify(
                SHCNE_ASSOCCHANGED as i32,
                SHCNF_IDLIST,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
    }
    Ok(status(&routes, &inspect(&routes, None)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_path_case_may_vary_in_a_raw_shell_command() {
        let expected = &routes(r"C:\Program Files\Fylura\fylura.exe")[0]
            .command
            .value;
        let other = expected.replace(r"C:\Program Files", r"c:\PROGRAM FILES");
        assert!(matches_entry(&other.to_reg_value(), expected));
        assert!(!matches_entry(
            &other.replace("open-folder", "OPEN-FOLDER").to_reg_value(),
            expected
        ));
        assert!(!matches_entry(
            &other.replace("fylura.exe", "other.exe").to_reg_value(),
            expected
        ));
        let mut malformed = other.to_reg_value();
        malformed.bytes.extend_from_slice(&[0, 0]);
        assert!(!matches_entry(&malformed, expected));
        assert!(!matches_entry(&"fylura.open".to_reg_value(), "Fylura.open"));
    }
}
