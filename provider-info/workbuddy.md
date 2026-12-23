# WorkBuddy 客户端协议（腾讯 WorkBuddy 中国版）

> 只记录结论, 不记录分析过程。
> 每条结论标明来源: `<模块名/包名>` + `@ "<可搜索锚点>"`; 抓包/实测结论写 `来源: 抓包` / `来源: 实测`。

* 文档更新日期: 2026-12-23(解包 5.13.2 复核)
* 版本(安装包文件名里): `5.13.2.46730741`
* 解包方式: NSIS 安装包 → `$PLUGINSDIR/app-64.7z` → Electron `resources/app.asar` 解包
  (`main/` + `@genie/agent-harness`); 登录前缀取自 `app.asar.unpacked/cli/product.json`
  @ `"prefixPath":"/plugin"`, 实际路由 = `/v2${prefixPath}/...`
  ⚠️ `cli/product.json` 等在 `app.asar.unpacked` 下(不在 asar 内), 目录清单用自写脚本 `asar_x.js list/get/grep` 读。
* 最新版客户端获取方式: 版本查询 `GET https://www.workbuddy.cn/v2/update?platform=workbuddy-win32-x64-user` → `version` + `url` + `sha256hash`; 当前 Windows x64 直链 `https://download.codebuddy.cn/workbuddy/saas/win32-x64-user/WorkBuddy-win32-x64-user-5.13.2.46730741-396a5079.exe`

## 解包复核(2026-12-23, 5.13.2)

* 客户端版本: `resources/app/package.json` @ `"name": "@genie/workbuddy-desktop", "version": "5.13.2"`;
  CLI 侧 `app.asar.unpacked/cli/package.json` @ `"name": "@genie/agent-cli", "version": "2.185.0"`(与桌面端版本号**不同**, 别混用)。
* 产品配置: `app.asar.unpacked/cli/product.json` @ `"productName": "WorkBuddy"` / `"applicationName": "WorkBuddy"` /
  `"endpoint": "https://www.workbuddy.cn"` / `"stagingEndpoint": "https://staging.workbuddy.cn"` /
  `"genieVersion": "5.13.2"` / `"commit": "396a5079cb16c7d9d49ab5d5883f41eebff8c92c"` /
  `"date": "2026-12-16T13:08:03.995Z"`。
  commit 与下载 URL 里的 `396a5079` 一致。同目录还有 `product.{cloudhosted,internal,ioa,selfhosted}.json`(其他部署形态)。
* 品牌 UA: `main/connector-harness-marketplace.js`
  @ `` "User-Agent":`WorkBuddy/${ms.WORKBUDDY_CLIENT_VERSION}` ``, 其中
  `WORKBUDDY_CLIENT_VERSION` ← `getWorkbuddyAuthClientVersion()` ← `process.env.WORKBUDDY_APP_VERSION`,
  而 `WORKBUDDY_APP_VERSION` 在 `main/main-bootstrap.js` @ `process.env.WORKBUDDY_APP_VERSION=e.appVersion;`,
  `e.appVersion` = `electron.app.getVersion()`(见 `main/index.js` @ `appVersion:electron.app.getVersion()`) = `5.13.2`。
  ⇒ UA 恒为 `WorkBuddy/5.13.2`, **不是** `buildWorkbuddyBrandUserAgent`(该名字在 5.13.2 里已不存在, 勿再引用)。
* `X-IDE-Type`/`X-IDE-Name`/`X-Product` 恒为 `WorkBuddy`; `X-IDE-Version` 取 `platformVersion`(同 `productVersion`)。
* 业务码**未变**: `main/app-config-keys.js` @ `Ie=new Set([11217,12151])`(登录未就绪);
  `main/sandbox-file-access.js` @ `11128:请求被拦截,请重新发送`。
* 登录路由**未变**: `main/app-config-keys.js` @ `` {id:`login.state.create`,method:`POST`,pathPattern:`/v2/*/auth/state`} `` /
  `` {id:`login.token.poll`,method:`GET`,pathPattern:`/v2/*/auth/token`} ``。
* 续期端点**未变**: `main/common2.js` @ `` post(`/v2${this.prefixPath}/auth/token/refresh`,{},{headers:{...this.enterpriseHeaders(e.auth),"X-Refresh-Token":e.auth.refreshToken,"X-Auth-Refresh-Source":`plugin`,...}}}) ``。
* 模型目录**未变**: `main/server.js` @ `` getJson(`listAvailableModels`,`/v2/enterprises/personal/models`) ``。
* 余额端点**未变**: `main/account.js` @ `` post(`${this.resourcePrefix}/billing/meter/get-user-resource-summary`,{}) ``。
* 签到端点**未变**: `main/account.js` @ `` postCheckin(`${this.billingPrefix}/billing/meter/checkin-activity-status`) ``,
  同文件另有 `/billing/meter/daily-checkin`; `main/device-token.js`
  @ `` match:/\/billing\/meter\/(daily-checkin|checkin-activity-status)$/ `` 确认这两个路径带设备令牌分类。

## 登录

* Electron 客户端, 登录走 account-scoped-external-link(浏览器授权 + 轮询换 token)。
  来源: 抓包 + 实测
* 主 endpoint: `https://www.workbuddy.cn`; 备用 origin `https://copilot.tencent.com`(failover)、
  `https://wb.tencentbuddy.com`(灾备)。
* 流程:
  1. `POST /v2/plugin/auth/state?platform=workbuddy` body `{}`, 头 `X-No-Authorization: true` 等四个 `X-No-*: true`
     → `{"code":0,"data":{"state","authUrl"}}`
  2. 打开 authUrl, 用户网页登录
  3. `GET /v2/plugin/auth/token?state=<state>`(头同①)→ 未就绪 `code=11217`; 就绪返回
     `{accessToken, refreshToken, tokenType:"Bearer", expiresIn, expiresAt, refreshExpiresIn, refreshExpiresAt, domain, enterpriseId}`
  4. `GET /v2/plugin/account`(`Authorization: Bearer <accessToken>`)→ `{uid, uin, nickname, ..., enterpriseId, ...}`
     (多账号列表是 `GET /v2/plugin/accounts` → `data.accounts[]`, 结构相同)
* 另有设备码登录 `POST /v2/plugin/device/auth/code`(客户端内 1 处, 本实现未用)。
* 轮询间隔 **1 秒**, 总超时 **5 分钟**。account 未就绪 → `code=12151`。
* 需持久化: `accessToken`/`refreshToken`/`expiresAt`/`refreshExpiresAt`/`uid`(→ `X-User-Id`)/
  `enterpriseId`(→ `X-Enterprise-Id`)/`domain`(→ `X-Domain`)。

## 模型列表

* 主源: `GET https://www.workbuddy.cn/v2/enterprises/personal/models`, 头 `User-Agent: WorkBuddy/5.13.2`(缺失回 `code=12403`)。
  UA 格式恒为 `WorkBuddy/<桌面端版本>`(易变: 随客户端版本递增, 格式本身不变)。
* 备源: `GET https://www.workbuddy.cn/v3/config`(超时 5s, 结构同上)。
* 响应: `{"code":0,"data":{"models":[{id,name,credits,vendor,maxInputTokens,maxOutputTokens,
  supportsToolCall,supportsImages,supportsReasoning,reasoning:{...}}],"agents":[{name:"cli", models:[...]}]}}`。
* **只暴露 `name == "cli"` 的 agent 的 `models[]`**: `data.models[]` 含图像/视频/补全类条目,
  调用对话端点会回 `code=11102`。
* `id` → model id, `name` → 显示名, `owned_by` 固定 `workbuddy`。
* `maxInputTokens` → 上下文窗口; `maxOutputTokens` → 默认输出上限; `supportsImages` → `input_modalities` 含 `image`。
* `credits` **就是计费倍率**: 形如 `x0.51 credits`/`x0.00`, 去掉前缀 `x` 与 ` credits` 单位后解析为数值 → `rate`。
  无 `credits` 字段的(如 `auto`)倍率未知, 不输出倍率后缀。

## 对话

* 端点: `POST https://www.workbuddy.cn/v2/chat/completions`(标准 OpenAI Chat Completions)。
* 头: `Authorization: Bearer <accessToken>` + `Content-Type: application/json` + `Accept: text/event-stream` +
  `X-User-Id: <uid>` + `X-Enterprise-Id`/`X-Tenant-Id`(企业账号) + `X-Domain`(多租户)。
* **上游只支持流式**: `stream:false` 回 `code=11101`。
* 请求体标准 OpenAI 字段: `model`/`messages`/`stream`/`tools`/`tool_choice`/`temperature`/`stop`/`max_tokens`。
* `max_tokens` 对 `o1/o3/o4/gpt-4.1/gpt-5` 前缀模型须改写为 `max_completion_tokens`。
* 图片: `{"type":"image_url","image_url":{"url":"data:image/png;base64,..."}}`, 仅 `supportsImages=true` 的模型可发。
* 必须忽略(不发送): `reasoning_effort`/`thinking`/`prompt_cache_key`(上游支持前缀缓存, 但本项目不发送该字段)。
* 音频/视频输入: 上游仅文本 + 图片。Responses API: 官方部分模型可走 `/v1/responses`, 本协议只覆盖 Chat Completions。
* 响应为纯 `data:` 帧(无 `event:` 行), 标准 OpenAI chunk, 末尾 `data: [DONE]`。
* ⚠️ 解析要点:
  * **中间帧的 `finish_reason` 是空串 `""` 而非 `null`**, 只有最后一帧才给真实取值。须把空串当缺失。
  * `usage` 在中间帧恒为 `null`, 真实 usage 只在结束帧; 须忽略 `null`。
  * `delta.function_call` 在结束帧可能是 `{"name":"","arguments":""}`(空串等价缺失), 不可误判为一次工具调用。
  * 工具调用后续分片的 `id`/`name` 可能为空串, 不可覆盖已累积值。
  * usage 额外字段: `prompt_cache_hit_tokens`/`prompt_cache_miss_tokens`/`prompt_cache_write_tokens`/`credit`(费用权重, 非 token 数)。
    思考 token 在 `completion_tokens_details.reasoning_tokens`。

## 令牌刷新

* 端点: `POST https://www.workbuddy.cn/v2/plugin/auth/token/refresh`。
* 头: `X-Refresh-Token: <refreshToken>` + `X-Auth-Refresh-Source: plugin` + `X-Enterprise-Id`/`X-Tenant-Id`(企业账号)。
* body `{}` → `{"code":0,"data":{accessToken, refreshToken, expiresIn, expiresAt, refreshExpiresIn, refreshExpiresAt}}`。
* 到期时间按 `expiresAt = now + expiresIn*1000` 计算, refresh 侧同理。
* 刷新回 **401/403** → 判定登录失效, 需重新登录。对话 401 时先 refresh 再重放一次请求。

## 余额获取

* 个人账号: `POST https://www.workbuddy.cn/billing/meter/get-user-resource-summary`, 头 `Accept-Language: zh|en`
  → `{"code":0,"data":{"Packages":[{PackageCode, CycleTotalCapacity, CycleRemainCapacity, CycleUsedCapacity}], "IsPaidUser":true}}`。
* `creditsTotal = Σ CycleTotalCapacity`, `creditsLeft = Σ CycleRemainCapacity`。
* ⚠️ 额度字段实际可能返回**数字或字符串**(个人账号实测返回 `"2262"`), 两种都要兼容。
* 企业账号: `POST https://www.workbuddy.cn/v2/billing/meter/get-enterprise-user-usage`,
  头 `X-Enterprise-Id` → `{"code":0,"data":{"limit_num":<总额度>,"used_num":<已用>}}`。`limit_num == -1` 表示无限额度。

## 签到

* 端点:
  * `POST /v2/billing/meter/checkin-activity-status` → `{"code":0,"data":{active, today_checked_in, streak_days, daily_credit, ...}}`
  * `POST /v2/billing/meter/daily-checkin` body `{}` → `{"code":0,"data":{credit:100, streak_days:1, is_streak_day:true}}`; 失败 `{"code":1001|1002|1003,"msg":"..."}`
* 错误码: `1001` 已领取 / `1002` 不符合条件 / `1003` 活动已结束。
* ⚠️ 官方桌面端会带 `X-Device-Token`(图灵 SDK 设备令牌), **中国版实测无需该头**:
  个人账号带现有认证头 + 空请求体 `{}` 即可领取(`code=0`、`credit=100`)。

## 异常响应

* 信封类接口(`/v3/config`、`/billing/*`、`/v2/plugin/*`): HTTP 200 + `{"code":0,"data":...}`,
  `code != 0` 即失败, `msg` 为文案。
* 对话 HTTP 错误: 非 200, body 为 `{"code":<数字>,"msg":"...","displayMsg":{"zh":"...","en":"..."}}`(**不是** OpenAI `error` 对象)。
* 对话流内错误: HTTP 200, SSE 帧中出现 `{"code":11140,"msg":...}`(**无 `choices`**)。
* 应有则解析 `displayMsg.zh`/`displayMsg.en`(官方优先用它呈现), 否则只剩 `msg` 原文。
* 流内错误帧判据: **无 `choices`** 且带 `code`/`msg`。有 `choices` 的帧即使正文出现「审核」等字样也不是错误帧。
* 错误码:
  * `11128` Request blocked(渠道校验失败) → InvalidRequest
  * `11140` 账号被风控限制 → InvalidRequest
  * `11141` 模型已下线 → InvalidRequest
  * `401`/`403` 认证失效 → 先 refresh, 失败则需重登
  * `429` 限流 → RateLimit
  * `400` 参数错误 → InvalidRequest
  * `5xx` 服务端错误 → Upstream
* 上下文超限: 上游以 `displayMsg` 文案表达, 需结合文案(含 `context`/`maximum context` 等字样)
  与目录 `maxInputTokens` 双重判定。
