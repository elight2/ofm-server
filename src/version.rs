//! 程序版本号。
//!
//! 唯一来源是 `Cargo.toml` 的 `package.version`（编译期由 cargo 注入
//! `CARGO_PKG_VERSION`）。各子命令与服务模式启动日志都用这里输出，
//! 避免多处硬编码版本号而互相不一致。

/// 版本号，例如 `1.0.1`。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// `ofm-server <版本>`，用于服务启动日志与各命令输出。
pub fn label() -> String {
    format!("ofm-server {VERSION}")
}

/// 在命令输出开头打印版本行。
///
/// 立即 flush：stdout 重定向到文件时是块缓冲，不 flush 会让版本行跑到
/// 后续 `tracing` 日志之后。`clap` 的 `--version` 由 `#[command(version)]`
/// 单独处理，不经过这里。
pub fn print() {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", label());
    let _ = out.flush();
}

/// 版本行打印到 stderr。
///
/// `ofm-server config` 的 stdout 是纯配置文本（会重定向成 `config.toml`），
/// 版本行只能走 stderr，否则配置文件里会多出一行。
pub fn print_stderr() {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{}", label());
}
