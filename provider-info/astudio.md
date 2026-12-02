# AStudio 客户端协议（讯飞 AStudio / 星辰 AStudio）

> 只记录结论, 不记录分析过程。
> 每条结论标明来源: `<模块名/包名>` + `@ "<可搜索锚点>"`; 抓包/实测结论写 `来源: 抓包` / `来源: 实测`。

* 文档更新日期: 2026-12-02
* 版本(安装包文件名里): `3.7.1`(Windows x64, 安装包 `AStudio-3.7.1-windows.exe`)
* 解包方式: 安装包是 **.NET 自定义安装器**(非 NSIS/Inno/7z 标准封装), `7z l` 只识别到外层 PE(`Name = AstronInstaller.dll`)。
  真正的应用载荷是一段内嵌 **7z 归档**(LZMA2, `Blocks = 551`), 从 PE 尾部起, 需按 7z 签名定位后裸解:
  1. 在文件里找 `7z` 魔数(字节 `37 7a bc af 27 1c`)首次出现处 → 本版为偏移 `11907982`(`0xB5AE8E`);
     之后还有两处是 7z 结构内的假签名(在归档末尾), **只取第一处**。
  2. `dd if=AStudio-3.7.1-windows.exe of=payload.7z bs=1 skip=11907982`(或 python 切片), 用 `7z x payload.7z` 解出。
     根目录为 `locales/`、`resources/`。
  3. `resources/app.asar` 是 Electron asar(标准格式, 头部 `04 00 00 00` + 长度 + JSON 清单)。
     可直接用 Python 解析 asar 头(`json` 清单, 文件 `offset` 相对 `16 + 头部长度对齐`)取任意文件, 无需 `asar` 工具。
     也可先 `7z` 只解出 `resources/app.asar` 存盘, 再用脚本抽取。
  4. **代码全在 `apps/` 下的 JS 里**, 无需运行客户端。`app.asar.unpacked/` 只有二进制原生模块(可忽略)。
* 最新版客户端获取方式: 版本查询 `GET https://agent.xfyun.cn/xingchen-studio/client/releases/latest` → `data[]` 每项含 `platform`(`win`/`mac`)、`arch`、`version`、`downloadUrl`、`fileName`、`size`、`sha512`、`pubDate`(该端点**无需登录**); 当前 Windows x64 直链 `https://astudio-cdn.xf-yun.com/downloads/astroncode_package/AStudio-3.7.1-windows.exe`, macOS arm64 直链 `https://astudio-cdn.xf-yun.com/downloads/astroncode_package/AStudio-3.7.1-arm64.dmg`。
  (来源: 下载页 `https://agent.xfyun.cn/studio-download` 前端资源 @ `dfe="/xingchen-studio/client/releases"`,`ffe=()=>Lt.get(\`${dfe}/latest\`)`。)

## 客户端架构(定位代码用)

* Electron 桌面壳(`apps/desktop/dist-electron/`) + 内嵌 Node 服务(`apps/server/dist/`, 单个 `index.mjs` ~6MB)。
  桌面壳在本机回环(`127.0.0.1`, 自动选端口)起 HTTP/WS 服务, 前端页面与上游转发都经此服务。
  来源: `apps/desktop/dist-electron/main.js` @ `"Failed to reserve loopback port"`; `apps/server/dist/index.mjs` @ `'canListenOnHost(port, "127.0.0.1")'`
* 上游域名分两层(易变: 环境切换):
  * 门户/账号/登录(`agent.xfyun.cn` 反代 + `sso.xfyun.cn` SSO)。
  * 推理/业务 API: `https://astronstudio-api-volces-prod.xf-yun.com`(预发为 `-pre`, 测试为 `-test`)。
    来源: `index.mjs` @ `"astronCodeApiUrl"`、@ `"astronstudio-api-volces-prod.xf-yun.com"`
* 服务端路由前缀集中: 登录/会话在 `/api/astron-auth/*`, 本机会话在 `/api/auth/*`;
    模型网关 `maasBaseUrl = ${astronCodeApiUrl}/model-gateway/v1`(`chat/completions` / `responses` 两种协议)。
    来源: `index.mjs` @ `"/api/astron-auth/init-app"`、@ `"maasBaseUrl"`、@ `"record.protocol === \"chat_completions\""`
* 登录方式(待分析确认): 微信扫码(`/api/astron-auth/qr-code`+`qr-poll`)、短信(`/api/astron-auth/send-sms-code`+`login/sms`)、
    密码(`/api/astron-auth/login/password`)。whoami: `GET /v1/user-auth-credential/whoami`。
    来源: `index.mjs` @ `"/api/astron-auth/qr-code"`、@ `"whoami"`

<!-- 以下各段按 template 逐段补全 -->

## 登录

## 模型列表

## 对话

## 令牌刷新

## 余额获取

## 签到

## 异常响应
