# MiniMax Code 客户端协议

> 只记录结论, 不记录分析过程。
> 每条结论标明来源: `<模块名/包名>` + `@ "<可搜索锚点>"`; 抓包/实测结论写 `来源: 抓包` / `来源: 实测`。

* 文档更新日期: 2026-12-23(按最新版客户端解包复核: Windows NSIS 包 + `app.asar`)
* 版本(安装包文件名里): `3.1.29`
* 复核记录: 2026-12-28 再次解包最新版(x64 Windows `3.1.29`)逐项核对下列锚点, 全部一致; 版本未变, 代码无改动。
* 解包方式: Windows 包是 NSIS, 用 `7z x` 解出 `$PLUGINSDIR/app-64.7z`, 再解出 Electron `resources/app.asar`;
  目录清单用自写脚本 `asar_x.js list/get/grep` 读(不整体落盘), 协议常量取
  `node_modules/@mavis/oauth-core/dist/{contracts,endpoint-config,oauth-client}.js`、
  `node_modules/@mavis/local-runtime-v2/dist/service/model-system/official-model-config-sync.js`、
  `node_modules/@mavis/shared/dist/minimax-code-user-agent.js`、`dist/main/utils/tool.js`。
* 最新版客户端获取方式: 版本查询 `GET https://code.minimax.cn/v1/api/config/web/common_config?filter=agent_config,...` → `data.agent_config.cnX64WindowsDownloadUrl`(文件名里含版本); 当前 Windows x64 直链 `https://filecdn.minimax.chat/public/minimax-agent-prod/release/MiniMax%20Code%20Setup%203.1.29-x64.exe`

## 解包复核(2026-12-23, 3.1.29)

* 客户端版本: `resources/app/package.json` @ `"name": "@mmx-agent/electron", "version": "3.1.29"`。
* 桌面 UA(目录接口用): `MiniMax Code.exe` 里 `Chrome/148.0.7778.280` / `Electron/42.11.16`
  → 拼成 `…MiniMax/3.1.29 Chrome/148.0.7778.280 Electron/42.11.16 Safari/537.36`。
  ⚠️ `Chrome`/`Electron` 版本号**未变**, 只有 `MiniMax/<版本>` 随客户端递增。
* OAuth 契约**未变**: `node_modules/@mavis/oauth-core/dist/contracts.js`
  @ `MCODE_OAUTH_CLIENT_ID = 'mcode-public'` / `MCODE_OAUTH_SCOPES = ['agent.default']` /
  `MCODE_OAUTH_AUDIENCE = 'agent-backend'`。
* OAuth 端点**未变**: `node_modules/@mavis/oauth-core/dist/endpoint-config.js`
  @ `prod: 'https://account.minimax.cn'` /
  `deviceAuthorizationEndpoint: \`${accountOrigin}/oauth2/device/code\`` /
  `tokenEndpoint: \`${accountOrigin}/oauth2/token\`` / `revocationEndpoint: \`${accountOrigin}/oauth2/revoke\``。
* 设备码轮询: `node_modules/@mavis/oauth-core/dist/oauth-client.js`
  @ `const intervalSec = usesAccountUserCodePolling && rawInterval !== undefined ? rawInterval / 1_000 : (rawInterval ?? 5);`
  —— 服务端下发 `interval`(秒), 缺省 5; `slow_down` 时 `intervalMs += 5_000`。
  本实现按响应里的 `interval` 轮询(实测服务端下发 3s), `slow_down` 时 `interval += 5`。
* 模型目录路径与 query **未变**: `official-model-config-sync.js`
  @ `const url = new URL('/mavis/api/v1/models', managedBaseUrl); url.searchParams.set('region', region); url.searchParams.set('buildEnv', buildEnv);`。
* 对话 baseURL **未变**: `node_modules/@mavis/config/dist/managed-preset-urls.js`
  @ `'cn-prod': 'https://code.minimax.cn/mavis/api/v1/llm/v1'` 与
  `urls.add('https://agent.minimax.cn/mavis/api/v1/llm/v1')`(实际对话域名)。
* 余额端点**未变**: `node_modules/@mavis/local-runtime-v2/dist/service/subscription-quota/subscription-quota.js`
  @ `'/matrix/api/v1/commerce/get_membership_info'`。
* 签到端点**未变**: `out/_next/static/chunks/82758-*.js`
  @ `get("/minimax-cloud/api/v1/signin/status")` / `post("/minimax-cloud/api/v1/signin/claim",{})`。
* 对话/账号侧 UA 标识**未变**: `node_modules/@mavis/shared/dist/minimax-code-user-agent.js`
  @ `export const MINIMAX_CODE_USER_AGENT = 'MiniMaxCode';`。
  ⇒ 托管协议请求(对话等)的 UA 固定为 `MiniMaxCode`(不带版本号), **不随客户端版本变**。
  另有 `dist/main/utils/tool.js` @ `getStandardUserAgent()` 用
  `electron.app.userAgentFallback.replace(/@mmx-agent\/electron\/[\d.]+\s+/, '').replace(/\s+Electron\/[\d.]+/, '')`,
  产出 `MiniMaxAgent Mozilla/5.0 (…) … Chrome/… Safari/…`(去 Electron 标识)。

## 登录

* OAuth 2.0 Device Code Grant + PKCE, `client_id = mcode-public`。
  来源: 抓包 + 读 TS 源码
* 端点(海外 `account.minimax.io`):
  * 设备码 `POST https://account.minimax.cn/oauth2/device/code`(`x-www-form-urlencoded`)
  * 令牌 `POST https://account.minimax.cn/oauth2/token`(同上)
  * 撤销 `POST https://account.minimax.cn/oauth2/revoke`
  * 确认页 `https://account.minimax.cn/oauth-authorize?user_code=<UC>&client_surface=desktop&download_source=default`
    (实测 `/device/code` 直接下发 `verification_uri_complete = https://account.minimax.cn/oauth-authorize?user_code=<UC>`,
    该地址回 200; 注意**不是** `/oauth2/authorize`, 后者回 401)
* `client_id`/`scope`/`audience` = `mcode-public`/`agent.default`/`agent-backend`。
* PKCE: 32 字节随机 → `code_verifier`(base64url 43 字符)→ `code_challenge = base64url(sha256(verifier))`。
* `/device/code` body: `client_id=mcode-public&scope=agent.default&audience=agent-backend
  &code_challenge=<43>&code_challenge_method=S256` → `{"device_code","expires_in":300,"interval":3,"user_code":"WVC4-3DE3",...}`。
* `/token` 每 3 秒一次: `grant_type=urn:ietf:params:oauth:grant-type:device_code
  &device_code&client_id&code_verifier` → `400 authorization_pending` 或 `200`。
* `user_code` 格式 `XXXX-XXXX`(4+4 大写字母数字)。轮询截止 `now + expires_in*1000`(300s)。
* 客户端侧 `/device/code`、`/token` **不带 cookie、不带 origin**。
* 轮询分支: `400 authorization_pending`/`200 {"status":"pending"}` 睡 `interval` 继续;
  `400 slow_down`/`200 {"status":"slow_down"}` `interval += 5s`; `access_denied`/`denied` 登录失败;
  `expired_token`/`expired` 超时。
* 凭证存储: `access_token`/`refresh_token`/`expires_at`(收到响应时刻 + `expires_in`*1000)。
  `expires_at` 是判断是否需刷新的**唯一**依据(无 JWT 可解), 缺失一律视为需刷新。
* `access_token`/`refresh_token` 都是**不透明串**(`mmoat_…`/`mmort_…`, 各 60 字符, 无 `.` 分隔),
  **无法从令牌读到期时间**, 只能用响应 `expires_in` 自算。
* 登录无法纯命令行完成: 设备码只是第一步, 账号确认页需微信扫码 + 手机号短信验证(`1200044`), 属浏览器侧。
  本实现只「打印 user_code + 轮询」。

## 模型列表

* 端点: `GET https://agent.minimax.cn/mavis/api/v1/models?region=cn&buildEnv=prod`。
* 头: `authorization: Bearer <access_token>` + `accept: application/json` + `user-agent: <Electron 桌面 UA>`。
  桌面 UA = `Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) MiniMax/<版本> Chrome/<版本> Electron/<版本> Safari/537.36`
  (易变: 客户端版本号随发布递增, 当前 `3.1.29` + `Chrome/148.0.7778.280` + `Electron/42.11.16`)。
* 目录接口**不带** `x-api-key`/`anthropic-version`/`x-mavis-*`; UA 是完整浏览器 UA 而非 `MiniMaxAgent`。
  两个 query 参数必须带。
* 响应: `{version, ttlSeconds:300, providers:[{providerId, config:{models:{...}, model_order, whitelist, options}}]}`。
* 映射: `config.models` 的 **key** → `id`(`minimax/MiniMax-M3.1-Flash`, 不用 `name`);
  `config.model_order` → 列表顺序; `limit.context`/`limit.output` → 上下文 512000/最大输出 128000;
  `modalities.input` 含 `image` → 支持图片; `thinking_config.mode` → `switchable`/`forced_on`。
* 忽略: `variants`、`capabilities.*`、`options.apiKey`(占位 `sk-xxx`)、`options.baseURL`(旧域名)、
  `whitelist`(含 `MiniMax-M2.7*` 但 `models` 未下发)、`ttlSeconds`(不缓存)。
* 目录**不提供**任何倍率/折扣字段 → 对外模型名不带 ` (x…)` 后缀。
* `providers` 空或 `models` 缺失 → 返回**空列表**而非报错。
* ⚠️ **目录路径不能从对话 baseURL 拼接**: 对话是 `…/mavis/api/v1/llm/v1/messages`,
  目录是 `…/mavis/api/v1/models`(少一级 `llm/v1`)。写死抓包路径。非 prod 环境是 `.example.invalid` 占位, 只需实现 prod。

## 对话

* 上游是 **anthropic-messages**, 不是 Chat Completions: 端点 `POST https://agent.minimax.cn/mavis/api/v1/llm/v1/messages`, SSE 流。
* 认证**双发** `x-api-key` + `authorization: Bearer`(同值, 均为 access_token)。
* 域名写死预设, 忽略目录下发的 `baseURL`: 目录回 `options.baseURL = agent.minimaxi.com/…`(旧域名, 列入 `LEGACY_MANAGED_PRESET_BASE_URLS`);
  真实对话全部打 `agent.minimax.cn`。

### 请求头

* 最少可用集: `content-type: application/json` + `anthropic-version: 2023-06-01` + 双认证头。
  实测只发 `authorization: Bearer` 也能成功(`x-api-key` 非必需), 但双发同值兼容性最好。
  `x-mavis-*`/`x-stainless-*`/`priority` 等均可省略。

### 请求映射

* `model` → 完整 ID(`MiniMax-M3.1-Flash`), **不是**展示名 `M3.1-Flash`。
* `max_tokens` → 本实现固定 `128000`(目录 `limit.output`; CC 请求无此字段)。
* `stream` 恒 `true`。
* `role=system`/`developer` → 拼成 `system: [{type:"text",text:"…"}]`(**数组**, 非字符串); 缺失合法。
* `role=user` → `{role:"user",content:[{type:"text",text:"…"}]}`。
* `role=assistant` + content → `{role:"assistant",content:[{type:"text",text:"…"}]}`。
* `role=assistant` + tool_calls → `{role:"assistant",content:[{type:"tool_use",id,name,input}]}`, 多个可并列。
* `role=tool` → `{role:"user",content:[{type:"tool_result",tool_use_id,content:"<字符串>",is_error:false}]}`。
* `tools[]` → `tools[{name,description,input_schema}]`, **`input_schema` 是对象**(不是字符串)。
* ⚠️ `tool_result.content` 是**字符串**, 不是 text 块数组; 多个结果并列在同一 user message。
* `tool_use.id` 格式 `call-<uuid v4>`, 与 `tool_result.tool_use_id` 一一对应。
* `tools[].eager_input_streaming: true`: 官方每个 tool 都带, 是否必需未知; 本实现不带。
* 图片块(仅 base64, **无 `url` 来源类型**): `{"type":"image","source":{"type":"base64","media_type":"image/png","data":"<base64>"}}`。
  `media_type` ∈ `image/jpeg|image/png|image/gif|image/webp`。下游 `image_url` 为 http(s) URL 时须**先下载再转 base64**。
* 必须忽略(不发送): `temperature`/`top_p`/`top_k`/`stop_sequences`/`metadata`/`service_tier`/
  `logprobs`/`seed`/`user`/`n`/`prompt_cache_*`(官方从不发送, 上游是否接受未知)。
* `response_format`: Messages 侧对应 `output_config.format = {type:"json_schema",schema}`, 本实现不转发。
* `tool_choice`: 上游**支持**(`auto`/`any`/`tool`/`none` 四形态实测 200), 本实现按 CC 四值映射。
  ⚠️ 无工具时**不要发** `tool_choice`(`any` 会因无工具被拒)。
* 音频输入无(`modalities.input` 只有 text/image/video); 视频输入官方在 payload 边界把 `video/*` 块改成 `{type:"video"}`, CC 无对应字段, 不实现。
* 思考强度**不转发**: 上游有两个互不通用落点, 按模型分(见下), 本实现请求体既不带 `thinking` 也不带 `output_config`。

### 思考强度(上游能力参考, 本协议不发送)

* 两个落点按模型分, 互不通用:
  * `MiniMax-M3`(`mode: switchable`): 有效 `thinking:{"type":"adaptive"|"disabled"}`;
    `output_config.effort` 完全无效; `on`/`off`/`enabled` 静默忽略; `budget_tokens` 不识别; 省略全部字段 → 不思考。
  * `MiniMax-M3.1-Flash`(`mode: forced_on`): 有效 `output_config:{"effort":"low"…"max"}`(单调生效);
    ⚠️ 发 `thinking:{"type":"disabled"}` 会 **HTTP 400**; `off` 静默忽略。
* `default` 与不传等价; Flash 省略全部字段 = 正常思考。档位集合由目录 `effort_options` 决定, **不硬编码**。
* 官方 UI 给 M3 的 `on`/`off` 是客户端内部字面量, 发到上游等于没发 —— 「发了字段 ≠ 生效」。

### 流式响应

* 帧序列(实测): `message_start` / `ping`(必须忽略) / `content_block_start` / `content_block_delta` /
  `content_block_stop` / `message_delta` / `message_stop`。
* `message_start` 的 `usage` **全是 0**, 真实用量只在 `message_delta`。
* `content_block_start.content_block.type` ∈ `text`/`thinking`/`tool_use`:
  * `thinking` 块增量用 `thinking_delta`(字段 `thinking`)
  * `tool_use` 块起始帧带 `id`/`name` 且 `input` **恒为 `{}`**; 增量用 `input_json_delta`,
    `partial_json` 逐片拼接, **首片为空串 `""`**, 随后才是 `"{"`/`"\"city\":\"北京\""`/`"}"`。
* `signature_delta` 收尾 thinking 块, 下游无对应概念, 丢弃。
* ⚠️ **`index` 是全局块序号**(thinking=0, text=1, tool_use=2…), 而下游 `tool_calls[].index` 须在工具内部从 0 连续编号 → **必须重映射**。
* `thinking` 块 → 下游 `reasoning_content` 扩展字段。
* `stop_reason` → `finish_reason`: `end_turn`/`stop_sequence` → `stop`; `max_tokens` → `length`; `tool_use` → `tool_calls`。

### usage 映射

* `message_delta.usage` 形状: `{"input_tokens","output_tokens","cache_read_input_tokens","service_tier","output_tokens_details":{"thinking_tokens"}}`。
* ⚠️ **`input_tokens` 不含缓存命中部分**(本项目最易错的一点): 同一 payload 走 `/count_tokens` 返回 206,
  流内 `input_tokens` 只有 78~79, 另计 `cache_read_input_tokens=128`; `78 + 128 = 206` ✅。
* 映射: `input_tokens + cache_read_input_tokens` → `prompt_tokens`(**必须相加**);
  `output_tokens` → `completion_tokens`; 前两者之和 → `total_tokens`;
  `cache_read_input_tokens` → `prompt_tokens_details.cached_tokens`;
  `output_tokens_details.thinking_tokens` → `completion_tokens_details.reasoning_tokens`;
  `cache_creation_input_tokens` 无对应位, 丢弃。
* 下游 `stream:false`: 上游恒 `stream:true`, 必须**聚合完整 SSE** 再拼单个 `chat.completion`;
  中途 `event: error` 应报错而不是吐半截内容。

### 思考过程回传

* assistant 历史消息里的 thinking 块: `{"type":"thinking","thinking":"…","signature":"<64 hex = 32 字节>"}`。
* 块序固定: `thinking` 在 `text` **之前**, 含工具时 `tool_use` 在 `text` **之后**。
* Anthropic 语义要求 thinking 块连签名原样回传, 否则可能 400。CC 无对应概念 → 本实现**丢弃**历史 thinking, 属已知能力损失。
* `cache_control` 断点不发送: 官方固定 3 处, 依赖其消息布局; 我方布局不同, 乱放可能降低命中率。
* `count_tokens` 端点不实现(CC 无对应端点)。

## 令牌刷新

* 端点: `POST https://account.minimax.cn/oauth2/token`。
* body: `grant_type=refresh_token&refresh_token=<RT>&client_id=mcode-public&scope=agent.default&audience=agent-backend`
  → `{"access_token":"mmoat_…","expires_in":43200,"refresh_token":"mmort_…","scope":"agent.default","token_type":"Bearer"}`。
* 响应不带新 RT 时沿用旧 RT。
* ⚠️ **RT 单次使用且轮换**: 成功一次后旧 RT 立刻 `400 {"error":"invalid_grant","...":"this refresh token can no longer be used…"}`。
  **必须立即落盘新 RT**, 否则只能重新登录。续期须**持锁串行**, 并发各刷一次会把对方 RT 打废。
* ⚠️ **AT 失效与 `expires_at` 无关**: 观测到磁盘 `expires_at` 仍指向未来但 AT 已 401。
  故 `chat` 对 401 必须刷一次再重试, 不能只靠时间窗。
* RT 失效 → 必须重新登录, 无其他恢复路径。

## 余额获取

* 端点: `POST https://code.minimax.cn/matrix/api/v1/commerce/get_membership_info?<完整 desktop query>`,
  body `{}`, `Authorization: Bearer <access_token>`。(2026-12-31 前为 `agent.minimax.cn` 无 query; 与签到一同切 code 域。)
* 取 `op_credit_summary.total_remaining_amount`(⚠️ **字符串**, 如 `"8437.456"`), 回退 `opcredit_balance`;
  两者都取不到返回 `None`(账号未开通计费, 不是错误)。
* ⚠️ `opcredit_balance`/`total_remains_credit` 可能都是 `0`, 与真实余额不符 —— **只能用 `op_credit_summary`**。
* 2026-11-17 实测(读路径): 签名头 `yy`/`x-timestamp`/`x-signature`、全部 query、`user_id`、前置 `get_user_extra_info`
  均**不需要**(去掉仍正确)。现按官方形态补齐完整 query + `user_id`(与签到一致), 直连仍成立。
* 余额不用 Token Plan 窗口额度(那是订阅制 5 小时/周额度, 与积分余额两回事)。

## 签到

* 端点:
  * `GET https://code.minimax.cn/minimax-cloud/api/v1/signin/status?<完整 desktop query>`
  * `POST https://code.minimax.cn/minimax-cloud/api/v1/signin/claim?<完整 desktop query>` body `{}`
* 头: `Authorization: Bearer <access_token>`、`origin`/`referer: https://code.minimax.cn`、
  `user-agent: MiniMaxAgent Mozilla/5.0 (Windows NT 10.0; Win64; x64) … Safari/537.36`(无 Electron 段)。
* **完整 desktop query**(官方客户端形态, 见 `api::code_query`):
  `device_platform=web&biz_id=3&app_id=3001&version_code=22201&unix=<ms>&timezone_offset=28800&is_desktop=1&desktop_version=3.1.29&sys_language=zh&lang=zh&uuid=fbff4064-1da5-475a-9066-b72aef8274e5&device_id=15693275&os_name=Windows&browser_name=Chrome&device_memory=4&cpu_core_num=6&browser_language=zh-CN&browser_platform=Win32&user_id=<realUserID>&op_ticket=undefined&screen_width=2308&screen_height=1238&client=desktop`。
* `user_id` 来源: `GET /v1/api/user/info?…&user_id=0` 响应 `data.userInfo.realUserID`(credential 不持久化, 每次签到取一次)。
* `timezone_offset`(秒)**必需**: 缺失回 HTTP 200 + `{"base_resp":{"status_code":1406010011,"status_msg":"invalid timezone_id"}}`。
  取值不影响返回哪一天, 本实现固定 `28800`。
* `POST` body 必须为 `{}`。签名头(`x-signature`/`x-timestamp`/`yy`)与 `acw_tc` cookie **暂不带**:
  抓包显示签名每批复用(多请求共用同一枚)、2026-11-17 实测去掉仍 200 → 服务端松散校验。
* 响应: `status` → `{"data":{"scene":2,"days":[{day_no,points,status,is_today,bonus_points}]},"base_resp":{"status_code":0}}`;
  `claim` → `{"data":{"claim_id","claim_result":2,"day_no":1,"points":400},"base_resp":{"status_code":0}}`。
* 字段: `days[].status` `1`未到/`2`可领/`3`已领/`4`停用; `days[].is_today` 今日那一格;
  `days[].points` 已含 `bonus_points`, 不要相加; `panel.scene` `0`未知/`1`首次/`2`进行中/`3`已完成/`4`异常;
  `claim_result` `1`本次领取成功/`2`今日已领(**幂等, 不是错误**)。
* 策略: 先 `GET status` 判今日 `status == 3` → `skipped` 不打 POST; `== 2` 才 `POST claim`;
  `claim_result == 2` → `skipped`; `base_resp.status_code != 0` → 协议错误。

### 签到不涨余额(根因: 写路径形态门控; 定位 2026-12-29, 修复 2026-12-31)

* **现象**: ofm-server 侧 `claim.log` 每次 `code=success, day N, 400 points, streak …`, 但 `balance`
  不随 +400 增长 —— `signin/claim` 返回 `claim_result=1` + 更新 panel, 却**静默 no-op**(不发积分、不持久化)。
* **同账号双 token 验证**(Win11 客户端 + ofm-server, 同一 `op_group_id=2109949810109846391`):
  Win11 经 mitmproxy 抓官方客户端点签到 → `POST signin/claim`(官方完整形态)返回 `claim_result=1, points=400`,
  随后 `get_membership_info` **`9079.775 → 9479.775`(+400 落账)**; ofm-server 侧 minimal 形态
  (`agent.minimax.cn` + 仅 `timezone_offset`)同样回 `claim_result=1`, 余额却恒 `9079.78` 不动。
* **根因**: 自研 claim 的**写路径被请求形态门控**。旧 minimal 形态下 `signin/claim` 只写 claim 响应与
  panel 状态、**不落 `op_credit_summary` 余额账本**; 官方形态(`code.minimax.cn` + 完整 desktop query 含
  `user_id` + `origin`/`referer`)才真发积分+持久化。`day_no` 是**连签制**(前一天持久化才推进), 故 12-30
  00:01Z 又领到 `day 2 success`(18:01Z 那次未持久化), 而 `signin/status` 把已领日重置为可领 → `day` 看似恒定。
* **此前排除项为何误判**(2026-12-29 全被推翻): 删参验证只跑在 `claim_result=2` **幂等路径**与**读路径**上 —
  「签名/query 去掉仍 200」测的是今日已领的幂等分支; 「host 同账号同余额」只比了 membership/status 读路径;
  **从未单独隔离写路径**(落账)的门控变量。
* **修复**(2026-12-31): claim/status/membership/user-info 切 `code.minimax.cn` + `api::code_query`(完整 query)
  + `fetch_user_id`(`user/info` 的 `realUserID`) + `origin`/`referer` + `CODE_UA`; 暂不带签名/cookie。
* **测试证据**(2026-12-31, testdata 账号, 来源: 抓包形态 + 功能测试): day 3 可领(`status=2 is_today`),
  基线 `9200` → `ofm-server claim minimax` → `claim.log` `success, day 3, 400 points, streak 3 days, cycle 3/7,
  balance 9600`(**+400 落账**); 复核 status day3 `2→3`、membership `9200→9600`。**到账即成功**。
* **`claim_result` 不写日志**: `claim.log` 只有 `code`/`detail`/`balance`/`delta`, 无 `claim_result`;
  `detail` 来自 `progress_details`(panel 进度), 不是领取结果。

## 异常响应

### OAuth

* 标准 OAuth 2.0 错误体(HTTP 非 2xx + 表单 POST): `{"error":"…","error_description":"…"}`。
* ⚠️ 同时兼容另一种表示: **HTTP 200 + `{"status":"pending"}`**, 两套按同语义分类。

### 对话 `/messages`

* 错误体: `{"type":"error","error":{"type":"invalid_request_error","message":"...","request_id":"…"}}`。
* 按 `error.type` 分类(`invalid_request_error`/`authentication_error`/`rate_limit_error`/`overloaded_error`/`not_found_error`)转下游 OpenAI 错误体。
* HTTP 401 → 刷新一次后重试; 刷新也失败(RT 失效)才映射下游 401。

### 模型目录 / 账号中心

* 目录: 无业务码信封, HTTP 非 200 即失败。
* 令牌失效: `401 {"error":"invalid access token"}`(**无信封、无 `code` 字段**)。
* 账号中心两套形状并存: `/oauth2/*` 用 `{"error",…}`; `/v1/api/user/*` 与 `/oauth2/login`
  用 `{"statusInfo":{code,httpCode,message,…}}`(**可能 HTTP 200 而 `code != 0`**, 如 `1200044`)。
  `/oauth2/login` 成功又是 `{code:0,msg:"ok",data:{…}}` 无 `statusInfo` → 两种形状都要兼容,
  `code`/`statusInfo.code` 任一非 0 即失败。
