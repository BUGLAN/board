//! 控制凭据按服务端地址和团队存放。Unix 使用私有目录和文件，Windows 用当前用户的 DPAPI 保护内容。

use board_core::{private, BoardError, ErrorCode, Result};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

pub(super) fn prepare() -> Result<NamedTempFile> {
    let root = root()?;
    let create = || -> io::Result<NamedTempFile> {
        private::create_dir_all(root.parent().expect("团队目录放在 .board 下"))?;
        crate::securetmp::create_private_dir(&root)?;
        NamedTempFile::new_in(&root)
    };
    create().map_err(file_error)
}

pub(super) fn save(tmp: NamedTempFile, url: &str, team: i64, key: &str) -> Result<()> {
    if !valid_key(key) {
        return Err(BoardError::new(ErrorCode::Internal, "服务端返回的控制凭据格式无效"));
    }
    save_at(tmp, &credential_path(&root()?, url, team), key).map_err(file_error)
}

pub(super) fn load(url: &str, team: i64) -> Result<String> {
    let root = root()?;
    let path = credential_path(&root, url, team);
    let read = || -> io::Result<String> {
        crate::securetmp::ensure_private_dir(&root)?;
        if !fs::symlink_metadata(&path)?.file_type().is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "团队凭据必须是普通文件"));
        }
        private::set_file(&path)?;
        let data = decode(fs::read(&path)?)?;
        String::from_utf8(data).map_err(io::Error::other)
    };
    let key = read().map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            BoardError::new(ErrorCode::NotLoggedIn, format!("没有团队 #{team} 的本地控制凭据，请在创建团队的机器和用户下操作"))
        } else {
            file_error(e)
        }
    })?;
    if !valid_key(&key) {
        return Err(BoardError::new(ErrorCode::Internal, format!("团队 #{team} 的本地控制凭据格式无效")));
    }
    Ok(key)
}

fn root() -> Result<PathBuf> {
    Ok(board_core::config::board_dir()?.join("teams"))
}

fn credential_path(root: &Path, url: &str, team: i64) -> PathBuf {
    let server = Sha256::digest(url.as_bytes());
    root.join(format!("{server:x}-{team}.key"))
}

fn save_at(mut tmp: NamedTempFile, path: &Path, key: &str) -> io::Result<()> {
    private::set_file(tmp.path())?;
    tmp.write_all(&encode(key.as_bytes())?)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

fn valid_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

fn file_error(error: io::Error) -> BoardError {
    BoardError::new(ErrorCode::Internal, format!("无法读写本地团队凭据：{error}"))
}

#[cfg(not(windows))]
fn encode(value: &[u8]) -> io::Result<Vec<u8>> {
    Ok(value.into())
}

#[cfg(not(windows))]
fn decode(value: Vec<u8>) -> io::Result<Vec<u8>> {
    Ok(value)
}

#[cfg(windows)]
fn encode(value: &[u8]) -> io::Result<Vec<u8>> {
    dpapi(value, true)
}

#[cfg(windows)]
fn decode(value: Vec<u8>) -> io::Result<Vec<u8>> {
    dpapi(&value, false)
}

#[cfg(windows)]
fn dpapi(value: &[u8], protect: bool) -> io::Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(value.len()).map_err(io::Error::other)?,
        pbData: value.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // Windows 用当前登录用户保护内容，只读输入并通过 LocalAlloc 返回结果。
    unsafe {
        let ok = if protect {
            CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let bytes = if output.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
        };
        LocalFree(output.pbData.cast());
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_are_scoped_and_written_privately() {
        let dir = tempfile::tempdir().unwrap();
        let path = credential_path(dir.path(), "https://one.test", 4);
        assert_ne!(path, credential_path(dir.path(), "https://two.test", 4));
        assert_ne!(path, credential_path(dir.path(), "https://one.test", 5));
        let key = "ab".repeat(32);
        save_at(NamedTempFile::new_in(dir.path()).unwrap(), &path, &key).unwrap();
        let stored = fs::read(&path).unwrap();
        #[cfg(windows)]
        assert_ne!(stored, key.as_bytes());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(decode(stored).unwrap(), key.as_bytes());
    }
}
