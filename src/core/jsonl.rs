//! 通用 JSONL 日志：读取与按条数裁剪。
//!
//! `claim.log` / `balance.log` 的落盘逻辑原本各写一份；这里只保留与记录结构
//! 无关的部分（追加、超限压缩、原子替换），具体解析仍由调用方负责。

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::core::paths::provider_dir;

/// 日志文件路径：`<root>/providers/<provider>/<file>`。
pub fn path(root: &Path, provider: &str, file: &str) -> PathBuf {
    provider_dir(root, provider).join(file)
}

/// 逐行解析读取。文件不存在、空行或解析失败的行都跳过。
pub fn load_with<T>(path: &Path, parse: impl Fn(&str) -> Option<T>) -> Vec<T> {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return Vec::new(),
    };
    BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| parse(&l))
        .collect()
}

/// 追加一条记录，并将文件裁剪到最近 `keep` 条。
///
/// 常态是纯追加（一次 `write` 就够）；只有超过上限（或上次压缩中途被打断
/// 留下多行超量）时，才「读全部 + 保留尾部 + fsync + rename」整体压缩。
pub fn append<T>(
    root: &Path,
    provider: &str,
    file: &str,
    keep: usize,
    entry: T,
    parse: impl Fn(&str) -> Option<T>,
) -> std::io::Result<()>
where
    T: Serialize,
{
    let path = path(root, provider, file);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }

    // 单行 JSON；记录字段都可序列化，理论上不会失败。
    let line = serde_json::to_string(&entry).map_err(std::io::Error::other)?;
    let line = format!("{line}\n");

    let over = match count_lines(&path) {
        Ok(n) => n + 1 > keep,
        Err(_) => true,
    };
    if !over {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        f.write_all(line.as_bytes())?;
        return Ok(());
    }

    let mut entries: Vec<T> = load_with(&path, parse);
    entries.push(entry);
    if entries.len() > keep {
        let start = entries.len() - keep;
        entries.drain(..start);
    }

    let mut text = String::new();
    for e in &entries {
        if let Ok(l) = serde_json::to_string(e) {
            text.push_str(&l);
            text.push('\n');
        }
    }

    let tmp = path.with_extension("log.tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    crate::core::atomicio::rename(&tmp, &path)?;
    Ok(())
}

/// 统计现有行数（文件不存在时为 0）。用于判断是否需要压缩，不解析 JSON。
fn count_lines(path: &Path) -> std::io::Result<usize> {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    Ok(BufReader::new(file).lines().count())
}
