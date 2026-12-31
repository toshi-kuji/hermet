//! Private files are fully written under a new name before replacing the previous file.
//! In particular, readers of admin.json never see a partial run description.
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

pub(super) fn write_private(path: &Path, content: &str) -> io::Result<()> {
    let temp = path.with_file_name(format!(".hermet-{}.tmp", super::token()?));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::{Foundation::GENERIC_WRITE, Storage::FileSystem::WRITE_DAC};
        // No other handle can read or modify the file while we install its ACL.
        options.share_mode(0).access_mode(GENERIC_WRITE | WRITE_DAC);
    }
    let mut file = options.open(&temp)?;
    let written = (|| {
        #[cfg(windows)]
        owner_only(&file)?;
        file.write_all(content.as_bytes())
    })();
    // Windows denies both rename and cleanup while our exclusive handle is open.
    drop(file);
    let result = written.and_then(|_| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(windows)]
fn owner_only(file: &fs::File) -> io::Result<()> {
    use std::{os::windows::io::AsRawHandle, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SetSecurityInfo,
                SDDL_REVISION_1, SE_FILE_OBJECT,
            },
            GetSecurityDescriptorDacl, DACL_SECURITY_INFORMATION,
            PROTECTED_DACL_SECURITY_INFORMATION,
        },
    };
    // Protected DACL (no inheritance), full control for the owner alone.
    let mut descriptor = null_mut();
    let mut acl = null_mut();
    let (mut present, mut defaulted) = (0, 0);
    // SAFETY: the descriptor is allocated by Windows. Its ACL remains valid until
    // LocalFree below. The borrowed handle stays open for this whole operation.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            windows_sys::core::w!("D:P(A;;FA;;;OW)"),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let result =
            if GetSecurityDescriptorDacl(descriptor, &mut present, &mut acl, &mut defaulted) == 0 {
                Err(io::Error::last_os_error())
            } else if present == 0 || acl.is_null() {
                Err(io::Error::other("missing owner-only file ACL"))
            } else {
                match SetSecurityInfo(
                    file.as_raw_handle(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    null_mut(),
                    null_mut(),
                    acl,
                    null_mut(),
                ) {
                    0 => Ok(()),
                    code => Err(io::Error::from_raw_os_error(code as i32)),
                }
            };
        LocalFree(descriptor);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusive_writer_closes_before_publish_and_failed_publish_cleanup() {
        let dir =
            std::env::temp_dir().join(format!("hermet-private-{}", crate::dev::token().unwrap()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("entry");
        write_private(&path, "first").unwrap();
        write_private(&path, "replacement").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "replacement");
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(write_private(&path, "cannot replace a directory").is_err());
        assert!(path.is_dir());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
