//! 命令行的附件：要上传的本地文件、下载到本地的文件。都不把整个文件读进内存（#791）。

use crate::backend::Backend;
use board_core::files::{self, Attachment};
use board_core::{BoardError, Result};
use std::fs::File;
use std::io::{Read, Seek};
use std::path::Path;

/// 检查过、准备上传的本地文件：开着，上传时从磁盘直接发
pub(crate) struct LocalFile {
    /// 整理过的文件名
    pub name: String,
    pub image: bool,
    pub size: u64,
    pub file: File,
}

impl LocalFile {
    /// 打开文件，按服务端的规则检查（类型、大小、内容和扩展名对得上），只读开头几个字节。`max` 是服务端的附件上限
    pub fn open(path: &str, max: usize) -> Result<LocalFile> {
        let unreadable = |e: std::io::Error| BoardError::usage(format!("读不到文件 {path}：{e}"));
        let mut file = File::open(path).map_err(unreadable)?;
        let meta = file.metadata().map_err(unreadable)?;
        if !meta.is_file() {
            return Err(unreadable(std::io::Error::other("不是普通文件")));
        }
        let mut head = Vec::with_capacity(files::HEAD);
        (&file).take(files::HEAD as u64).read_to_end(&mut head).map_err(unreadable)?;
        file.rewind().map_err(unreadable)?;
        let name = Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string());
        let (name, _, image) = files::check(&name, meta.len(), &head, max).map_err(|e| BoardError::usage(format!("{path}：{}", e.message)))?;
        Ok(LocalFile { name, image, size: meta.len(), file })
    }
}

/// 下载一个附件到 `to`：先写到旁边的临时文件，收完整了再改名，中途失败不留半截文件、不动已有的同名文件。
/// `private`：只有自己能读
pub(crate) fn save(be: &mut Backend, a: &Attachment, to: &Path, private: bool) -> Result<()> {
    let failed = |e: std::io::Error| BoardError::usage(format!("写入 {} 失败：{e}", to.display()));
    let part = to.with_file_name(format!(".{}-{}.part", a.id, std::process::id()));
    let mut file = if private { board_core::private::create_new(&part) } else { File::create(&part) }.map_err(failed)?;
    let got = be.download(a, &mut file);
    drop(file);
    let done = got.and_then(|()| std::fs::rename(&part, to).map_err(failed));
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}
