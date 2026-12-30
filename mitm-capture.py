#!/usr/bin/env python3
"""ofm-server 抓包脚本（mitmproxy addon）。

把经过代理的全部 flow（请求 + 响应）追加记录到 `~/ofm-capture.log`，
用于观察官方客户端的签到 / 余额等接口行为。

启动：

    mitmdump -s mitm-capture.py --listen-port 18080 --listen-host 0.0.0.0

客户端侧把代理指到 `192.168.1.2:18080`（Windows 虚拟机已安装
`~/.mitmproxy/` 的 CA 证书，HTTPS 即可解密）。

实现说明：
* 不依赖 `ctx`，直接文件追加写入，跨 mitmproxy 版本稳定；
* `response` 钩子记录完整 flow（请求行 / 头 / 体 + 响应头 / 体）；
* `error` 钩子记录只有请求没有响应（或响应异常）的 flow；
* `websocket_message` 钩子记录 WebSocket 消息（客户端可能有长连接）。
"""

import os
import time

# 抓包日志（追加写）。
LOG_PATH = os.path.expanduser("~/ofm-capture.log")

# 单个 body 超过此字节数则截断，并标注原始总大小。
MAX_BODY = 8192


def decode(content: bytes) -> str:
    """字节 → 可读文本（不可解码时退回 repr）。"""
    if not content:
        return ""
    try:
        return content.decode("utf-8")
    except UnicodeDecodeError:
        return repr(content)


def clip(text: str, total: int) -> str:
    """超过 MAX_BODY 截断并标注总大小。"""
    if len(text) > MAX_BODY:
        return f"{text[:MAX_BODY]}\n  …（截断，共 {total} 字节）"
    return text


def headers_of(items) -> str:
    """逐行渲染 header 列表。"""
    return "\n".join(f"    {name}: {value}" for name, value in items)


class OfmCapture:
    """每个 flow 写一段，段间用分隔线。"""

    counter = 0

    def load(self, loader) -> None:
        try:
            import importlib.metadata

            version = importlib.metadata.version("mitmproxy")
        except Exception:
            version = "?"
        self._write(
            "================================================================\n"
            f"session {time.strftime('%Y-%m-%d %H:%M:%S')} "
            f"(mitmproxy {version})\n"
            "================================================================\n"
        )

    # ---- 写入 ----

    def _write(self, text: str) -> None:
        with open(LOG_PATH, "a", encoding="utf-8") as f:
            f.write(text)
            f.flush()

    # ---- 钩子 ----

    def response(self, flow) -> None:
        self.counter += 1
        n = self.counter
        req = flow.request
        resp = flow.response
        body = req.get_content() or b""
        rbody = resp.get_content() or b""
        self._write(
            "\n================================================================\n"
            f"#{n}  {time.strftime('%Y-%m-%d %H:%M:%S')}\n"
            f"{req.method} {req.pretty_url}\n"
            "  request headers:\n"
            f"{headers_of(req.headers.items(multi=True))}\n"
        )
        if body:
            self._write(
                f"  request body ({len(body)} B):\n  "
                + clip(decode(body), len(body))
                + "\n"
            )
        self._write(
            f"  response: {resp.status_code} {resp.reason or ''}\n"
            f"{headers_of(resp.headers.items(multi=True))}\n"
        )
        if rbody:
            self._write(
                f"  response body ({len(rbody)} B):\n  "
                + clip(decode(rbody), len(rbody))
                + "\n"
            )
        self._write(
            "================================================================\n"
        )

    def error(self, flow) -> None:
        """无响应的 flow（TLS 失败、超时等）。"""
        err = flow.error
        if err is None:
            return
        if isinstance(err, tuple):  # 旧版 (Exception, message)
            exc, msg = err
        else:
            exc = err
            msg = str(exc)
        req = flow.request
        self.counter += 1
        self._write(
            "\n================================================================\n"
            f"#{self.counter}  {time.strftime('%Y-%m-%d %H:%M:%S')}  [ERROR]\n"
            f"{req.method} {req.pretty_url}\n"
            f"  error: {msg}\n"
            "================================================================\n"
        )

    def websocket_message(self, flow) -> None:
        """WebSocket 消息（客户端长连接）。"""
        try:
            message = flow.websocket.messages[-1]
            content = message.content
        except Exception:
            return
        text = decode(content) if isinstance(content, (bytes, str)) else str(content)
        kind = getattr(message, "type", "?")
        self._write(
            f"[ws #{self.counter}] {time.strftime('%Y-%m-%d %H:%M:%S')} "
            f"type={kind} ({len(text)} B)\n  "
            + clip(text, len(text))
            + "\n"
        )


addons = [OfmCapture()]