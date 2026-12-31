//! Uninstall can run under a different account after over-the-shoulder UAC.
//! A per-machine install and an HKCU handle are not proof of user intent.
use std::{
    fs::{File, OpenOptions},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{LocalFree, HANDLE},
    Security::{
        Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
        GetLengthSid, GetTokenInformation, IsValidSid, TokenUser, OWNER_SECURITY_INFORMATION, PSID,
        TOKEN_QUERY, TOKEN_USER,
    },
    Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, READ_CONTROL},
    System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    },
    UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId},
};

const DENIED: &str = "Cannot verify the interactive account and Fylura data owner. Sign in as the data owner, restore Explorer and startup settings there, then retry. Do not run cleanup as another user.";

// Copy the binary SID while the corresponding token buffer or security
// descriptor still owns it. Account names may be ambiguous across domains.
unsafe fn copy_sid(sid: PSID) -> Option<Vec<u8>> {
    if sid.is_null() || unsafe { IsValidSid(sid) } == 0 {
        return None;
    }
    Some(
        unsafe { std::slice::from_raw_parts(sid.cast::<u8>(), GetLengthSid(sid) as usize) }
            .to_vec(),
    )
}

fn user(process: HANDLE) -> Option<Vec<u8>> {
    unsafe {
        let mut raw = null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut raw) == 0 {
            return None;
        }
        let token = OwnedHandle::from_raw_handle(raw);
        let mut size = 0;
        GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut size);
        if (size as usize) < size_of::<TOKEN_USER>() || size > 65536 {
            return None;
        }
        let mut buf = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buf.as_mut_ptr().cast(),
            size,
            &mut size,
        ) == 0
        {
            return None;
        }
        copy_sid((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

fn shell_user() -> Option<Vec<u8>> {
    unsafe {
        let window = GetShellWindow();
        let mut pid = 0;
        if window.is_null() || GetWindowThreadProcessId(window, &mut pid) == 0 || pid == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let shell = OwnedHandle::from_raw_handle(handle);
        let mut confirmed = 0;
        if GetShellWindow() != window
            || GetWindowThreadProcessId(window, &mut confirmed) == 0
            || confirmed != pid
        {
            return None;
        }
        user(shell.as_raw_handle())
    }
}

fn same_owner(current: Option<Vec<u8>>, expected: Option<Vec<u8>>) -> Result<(), String> {
    if current.as_ref().is_some_and(|sid| !sid.is_empty()) && current == expected {
        Ok(())
    } else {
        Err(DENIED.into())
    }
}

pub fn verify_interactive_owner() -> Result<(), String> {
    same_owner(user(unsafe { GetCurrentProcess() }), shell_user())
}

pub(super) fn check_file(file: &File) -> Result<(), String> {
    unsafe {
        let mut owner = null_mut();
        let mut descriptor = null_mut();
        if GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        ) != 0
        {
            return Err(DENIED.into());
        }
        let sid = copy_sid(owner);
        LocalFree(descriptor);
        same_owner(user(GetCurrentProcess()), sid)
    }
}

pub(super) fn check_root(root: &Path) -> Result<(), String> {
    let file = match OpenOptions::new()
        .access_mode(READ_CONTROL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(root)
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(DENIED.into()),
    };
    let metadata = file.metadata().map_err(|_| DENIED)?;
    if !metadata.is_dir() || crate::app_data::redirected(&metadata) {
        return Err(DENIED.into());
    }
    check_file(&file)
}

// Elevated test runners can create files owned by the Administrators group.
// Give the disposable fixtures the same per-user owner as a normal profile.
#[cfg(test)]
pub(super) fn own_fixture(data: &Path, cache: &Path) {
    use windows_sys::Win32::{
        Security::Authorization::SetSecurityInfo, Storage::FileSystem::WRITE_OWNER,
    };
    let mut sid = user(unsafe { GetCurrentProcess() }).unwrap();
    for path in [
        data.to_owned(),
        cache.to_owned(),
        data.join(super::DATABASE_NAME),
        data.join(format!("{}-wal", super::DATABASE_NAME)),
        data.join(format!("{}-shm", super::DATABASE_NAME)),
        data.join(format!("{}-journal", super::DATABASE_NAME)),
    ] {
        if !path.try_exists().unwrap() {
            continue;
        }
        let file = OpenOptions::new()
            .access_mode(READ_CONTROL | WRITE_OWNER)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .unwrap();
        assert!(!crate::app_data::redirected(&file.metadata().unwrap()));
        if check_file(&file).is_err() {
            assert_eq!(
                unsafe {
                    SetSecurityInfo(
                        file.as_raw_handle(),
                        SE_FILE_OBJECT,
                        OWNER_SECURITY_INFORMATION,
                        sid.as_mut_ptr().cast(),
                        null_mut(),
                        null_mut(),
                        null_mut(),
                    )
                },
                0
            );
        }
        check_file(&file).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn elevated_foreign_and_unverified_accounts_are_denied() {
        assert!(same_owner(Some(vec![1]), Some(vec![1])).is_ok());
        for (a, b) in [
            (Some(vec![1]), Some(vec![2])),
            (None, None),
            (Some(vec![1]), None),
            (None, Some(vec![1])),
            (Some(vec![]), Some(vec![])),
        ] {
            assert!(same_owner(a, b).is_err());
        }
    }
}
