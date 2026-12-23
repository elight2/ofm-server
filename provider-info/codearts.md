# codearts 客户端协议（华为云 CodeArts Agent / 码道）

> 只记录结论, 不记录分析过程。
> 每条结论标明来源: `<模块名/包名>` + `@ "<可搜索锚点>"`; 抓包/实测结论写 `来源: 抓包` / `来源: 实测`。

* 文档更新日期: 2026-12-23
* 版本(安装包文件名里): `26.12.200`(Windows x64)
* 解包方式: 解包读打包 JS + 明文 curl 实测(本机 x86_64, 安装包 arm64, **从未运行官方客户端, 无抓包**)
* 最新版客户端获取方式: 无独立版本接口, 抓下载页 `https://codearts.huaweicloud.com/download.html` 解析 `latest/` 文件名里的版本号; 当前 Windows x64 直链 `https://codearts-agent-obs-cdn.huaweicloud.com/codearts/ai/latest/codearts-agent-x64-26.12.200-4447d67.exe`

## 打包版本对照

| 客户端 | 扩展 `package.json` `version` | 内核客户端版本常量 | `x-ot-client-version` |
|---|---|---|---|
| Windows x64 `26.12.200` | `26.12.200` | `126.12.2-20261218165442` | `126.12.2-20261218165442` |

* 早期批次(如 Windows `26.11.302`)扩展与内核版本号不同, 现批次**同号**。来源: `huaweicloud.codearts-snap/package.json` @ `"version": "26.12.200"`、`resources/app/extensions/huaweicloud.codearts-snap/agentkernelServer-linux-x64` @ `No="126.12.2-20261218165442"`。
* ⚠️ 内核常量要从**原生内核二进制**里读(`strings agentkernelServer-linux-x64 | rg -o '126\.[0-9.]+-[0-9]{14}'`),
  扩展侧的 `out/extension.js` 只含 SDK 版本串 `@ "@cloud/agentkernel-plugin-sdk","version":"126.12.2-20261218165442"`。
* `plugin-version` = 扩展 `package.json` 的 `version`(官方 kernel 的 `Md.plugin_version`)。
* `x-ot-client-version` = 内核打包时的客户端版本常量(官方 kernel 的 `_a`/`Ga`),
  官方在 **CLI 模式**下固定用它, 不取全局配置里的 `clientVersion`。
  来源: `out/extension.js` @ `"x-ot-client-version":Zr(!1)`, 而 `function Zr(t=!0){return Mm=Mm??dl(),t?`Vscode_${Mm.version}`:Mm.version}`
  —— `Zr(!1)` 即取 `package.json` 的 `version`。
* ⚠️ 这两个常量**随客户端版本递增**, 换版本后须重新解包核对。

## 登录

* OAuth2 + PKCE(`code_challenge_method` 原文是 **`"SHA-256"`**, 不是 `S256`) + DPoP。
* `client_id = codearts-snap`。OAuth 授权页 `https://codearts.huaweicloud.com/portal/authorize`。
* 上游**就是 OpenAI Chat Completions 兼容**, 只需适配与裁剪, 不需转换语义。
* 官方打包里**两套并存代码**: IDE 扩展(`extension.js`, PromptCenter 体系)与 agent kernel(Bun chunk, AgentCenter/inferhub 体系)。
  域名、端点、认证参数集**不同**, 实现须选定一侧。本实现以 kernel + 商业版可用路径为准。
* 认证是 **AKSK(SDK-HMAC-SHA256 签名) + security_token 双轨**: 有 AK/SK 用签名, 无 AK/SK 才用 `x-auth-token`。
  商业版 `x-auth-token` 实际是空串, 故**签名是主路径**。

### 授权页

* 端点: `GET {codeartsWebNewUrl}/portal/authorize`。
* query: `locale`、`uri_scheme=codearts-snap`、`client_id=codearts-snap`、`port=<回调端口>`、
  `code_challenge=<b64url(sha256(verifier))>`、`code_challenge_method=SHA-256`、`ticket_id=<uuid>`、
  `auth_callback_url=<encode(http://127.0.0.1:<port>/oauth/callback)>`、`plugin-name=<name>_vscode`、`plugin-version=<ver>`、`theme`。
* `CALLBACK_PATH = /oauth/callback`, 本地起 `127.0.0.1:<随机端口>`。verifier = 64 字节随机 → **128 个 hex 字符**。
* 回调可带 `code`(→ 换 token)或旧版 `secret`(→ ticket 端点换票)。
* kernel 版授权 URL 是 `{portal}/authorize?client_id=CodeArts_Tui&…`, **不带** `auth_callback_url`/`plugin-name`, 与扩展版不能混用。

### 换 token

* 端点: `POST https://sts.cn-north-4.myhuaweicloud.com/v1/oauth2/tokens`。
* 头: `DPoP: <ES256 dpop+jwt>` + `Content-Type: application/x-www-form-urlencoded` + `timeout: 60s`。
* 扩展: `grant_type=authorization_code&client_id=codearts-snap&code=<code>&code_verifier=<verifier>&redirect_uri=http://127.0.0.1:<port>/oauth/callback`;
  kernel: 同上, `client_id=CodeArts_Tui`, `redirect_uri=<callbackUrl>`。
* **DPoP**: 密钥 `ECDSA P-256`(`crv=P-256`,`kty=EC`); header `{typ:"dpop+jwt", alg:"ES256", jwk:<公钥>}`;
  claims `{htm, htu, iat, jti}`, `jti` = 64 hex(扩展侧; kernel 侧 32 hex)。
* ⚠️ **DPoP 密钥对与 PKCE verifier 必须随凭证持久化**, 续期要复用同一密钥。
* 响应 `data.credentials` = IAM 临时凭证: `access_key_id`/`secret_access_key`/`security_token`/`expiration`; 另返回顶层 `refresh_token`。
* 之后: `X-Security-Token`/`x-auth-token` = `security_token`; 签名用 `access_key_id`/`secret_access_key`。
* 校验: 空响应/`status != 200`/缺 `data.credentials` 均视为失败。

### ticket 换 token(IDE ↔ kernel 互通)

* 端点: `GET {chatDomain}/snap-manager/v1/login/ticket?ticket_id=<…>&secret=<…>`, 头 `plugin-name`、`plugin-version`。
* 响应: `{domain_id, user_id, user_name, credential:{access, secret, securitytoken, expires_at}}`。
* **不含 `refresh_token`** → 此路径凭证无法续期, 只能重新登录。
* 本实现: 回调有 `code` 优先走换 token; 只有 `secret` 时才走本端点(10×1s 重试)。

## 模型列表

* 端点: `GET https://snap-access.cn-north-4.myhuaweicloud.com/v1/model/builtin`。
* 头: `Content-Type: application/json` + `Agent-Type: PromptCenter` + `X-Language: zh-cn` +
  `X-Security-Token: <security_token>` + `X-Sdk-Content-Sha256: UNSIGNED-PAYLOAD`(**固定值, 不是空体 SHA256**)。
* `SignedHeaders` 须含 `content-type`/`agent-type`/`x-language`/`x-security-token`/`x-sdk-content-sha256`/`host`/`x-sdk-date`。
* 响应: `{count, builtinModels:[{model_id, model_name, enable, credit:[{ratio, ratio_display}],
  supports_images, max_tokens, context_window, ...}]}`。**倍率取 `credit[0].ratio`**(如 `GLM-5.2` → x0.05)。
* ⚠️ **模型数随账号/时间变化, 勿写死**: 文档曾记 12 个, 2026-12-02 实测为 **9 个**:
  `GLM-5.2`、`openpangu-2.1-pro`、`glm-5.3`、`glm-5.3-flash`、`glm-5.2-sft-harmony`、
  `deepseek-v4.1-flash-1017`、`kimi-k3`、`kimi-k3.1-pro`、`speed`。
* 被排除的来源(不要再试): xCenter/agent-center(商业版硬编码禁用)、extension PromptCenter(`x-auth-token` 空串不可复刻)、
  benefit 网关(业务恒回 `4000 invalid channel`)、内网 `snapengine-apig.cn-north-7`(公网 DNS 不解析)。
* 图片输入的判定: 上游按目录里的 `supports_images` 字段决定, **不是**官方客户端那份静态白名单。
  官方 CLI 的白名单常量 `hw()` 默认是 `Qwen3.6-27B-VL`、`Qwen3.5-397B-A17B-VL`(非 CLI 模式还多一个
  `Qwen3-VL-235B`), 但这两个模型**当前目录里并不存在**; 2026-12-02 实测真正支持图片的是
  `glm-5.3-flash`、`deepseek-v4.1-flash-1017`、`kimi-k3`、`kimi-k3.1-pro` 四个(均标 `supports_images=true`)。
  不支持图片的模型(如 `GLM-5.2`)会回 `InferHub.001001020.406`。

## 对话

* 端点: `POST https://snap-access.cn-north-4.myhuaweicloud.com/api/v2/chat/completions`。
* base URL 只来自 `options.baseURL` 或全局 `inferhubBaseUrl`(或 env `INFERHUB_BASE_URL` 逗号分隔取首个);
  两者皆空即配置错误(`InferhubBaseUrlMissing`, statusCode 555, 不可重试)。`XCENTER_BASE_URLS` 不参与 chat base。

### 请求头

* AKSK 分支(主路径):
  * `X-Security-token` = `security_token`(参与签名)
  * `X-Language` = `zh`/`en`
  * `model-id`/`model-name` = 模型 id/名称
  * `x-ot-client-type`/`x-ot-client-version`/`x-ot-function` = CLI 固定 `CLI`/`126.12.2-20261218165442`/`agent-tui`(易变: 版本常量, 见 §打包版本对照)
  * `x-ot-trace-id`/`x-ot-span-id`/`x-snap-traceid`/`x-ot-session-id`/`user-session-id`/`user-msg-id`/`created-time` 缺失则随机 UUID 或空串
  * `Content-Type: application/json`
* 签名器补 `Host`、`X-Sdk-Date`、`X-Sdk-Content-Sha256`、`Authorization`。
* 代码**未显式设置 `Accept`** —— 不要依赖 `Accept: text/event-stream`。
* token 分支: 只发 `x-auth-token` + 共有头, **不加** `X-Language`。商业版该值为空串。
* 不同进程头**不可混用**: kernel 用 `x-ot-client-*`; 华为 SDK(IAM/AKSK)用 `User-Agent: huaweicloud-usdk-nodejs/3.0`(已设则前缀拼接); extension 用 `DevKit-VSCode:<n>|<r>:D1`。

### 请求/响应映射

* 上游即 CC 形状, 客户端只做适配与裁剪: `messages`/`tools[].function.parameters` 直通(`tool_calls`、`role:tool` 直通)。
* `max_tokens`: 仅对 `o1/o3/o4/gpt-5/gpt-6` 系列改写为 `max_completion_tokens`。
* `stream`: 恒 `true`, 非流式本地聚合。`stream_options.include_usage` 由 provider 配置决定, 不是 CC 字段透传。
* 必须忽略(不转发): `response_format`/`logprobs`/`top_logprobs`/`n>1`(上游无处理);
  `stop`/`seed`/`user`(客户端会透传, 本实现不转发); 音频/视频输入无。
* 图片输入有, 但**仅限目录里 `supports_images=true` 的模型**, 否则上游回 `InferHub.001001020.406`(见 §模型列表)。
* `prompt_cache_*`: 官方 kernel 请求体**不带** `prompt_cache_key`(它是 ai-sdk 的 `setCacheKey` 选项, 默认 false),
  上游也会**自动**做内容前缀缓存(实测 `glm-5.3` 直连上游即有 ~2816 cached tokens)。
  故 `prompt_cache_key` 是**可选**字段: 带上了不会错, 同一 key 配不同内容也不会错误命中。
* 思考强度不转发: 官方档位由服务端 `POST /v1/model/thinking-variants` 按模型下发, 用户选择原样写进 `reasoning_effort`。
  本实现不发送该字段, 保持上游默认。
* 响应是标准 CC SSE, `data: [DONE]` 结束。
* 内容分流: `reasoning_content ?? reasoning` → reasoning; `content` → text。上游**不解析** `<think>…</think>`。
* `finish_reason`: `stop`/`length`/`content_filter`/`tool_calls`(工具轮次)。
* 工具增量按 **50 个 delta 或 4096 个 JS 字符**批处理(`text.length`, 非字节), 遇换行立即 flush。
* ⚠️ **上游把 usage 帧放在 `finish_reason` 帧之后**, 流驱动器见到终止事件就停读会丢 usage; 必须放行 `Finish` 之后的 `Usage` 事件。
* ⚠️ 上游**每帧都带 `usage: null`**, 全 0 的 usage 不得下发, 否则会盖掉后面的真值。
* usage 映射: `prompt_tokens = usage.prompt_tokens ?? 0`; `cached_tokens = usage.prompt_tokens_details.cached_tokens ?? 0`;
  `completion_tokens = usage.completion_tokens ?? 0`; `reasoning_tokens = usage.completion_tokens_details.reasoning_tokens ?? 0`;
  `noCache prompt tokens = prompt_tokens - cached_tokens`。
* ⚠️ **前缀缓存有最小长度**: 实测 2512 token 前缀命中 0; 2812 → 命中 2432; 3012 → 命中 2944。即可缓存前缀约需 **≥2560 token**。
  同请求连发 10 次约 1~2 次 `cached_tokens: 0`(上游抖动)。
  ⚠️ **不是所有模型都有前缀缓存**: `GLM-5.2` 多次实测(含直连上游)恒为 `cached_tokens=0`, 而 `glm-5.3` 可命中。
  本实现仍按**对话前缀**派生 `prompt_cache_key`(`ofm-<sha256>`, 取首条 system + 首条 user 内容与模型名哈希),
  便于把同一会话的请求归到同一组; 命中与否最终由上游决定。

### 排队

* 触发: HTTP 429 且响应头 `queue-status: queued`(`rejected` 走错误分支)。
* 端点: `GET {origin}/api/v1/concurrency/trace-queues/{traceId}` / `DELETE`(取消, best-effort)
  → `{status: queued|promoted|not_found, queue_length, queue_wait_time, retry_after}`。
* 轮询失败 ≥3 次放弃; `promoted` 后用原 body 重新 POST, 又 429-queued 则继续轮询。
* 队列总等待上限 12h, 超时返回不可重试的 429。轮询只走 token 分支, 该分支额外加 `app-id: CodeAgent3.0`、`is-need-queue: true`。
* 本实现不发进度帧, 仅延长超时。首 token 300s; 首 chunk 后改由 chunk 空闲 600s 控制。

### `maas_type: benefit`(不发送)

* ⚠️ 该头是**网关路由开关**, 不是「声明福利模型」: 带上它连普通模型 `GLM-5.2` 也 `404 APIG.0101.404`。
* 官方正确做法是先 `GET /api/v1/gateway/config` 判定是否福利模型, 命中才换 chat 基址。
* 本账号 `gateway/config` 的 `result` 为 `null`(无福利模型), 故**永远不加该头、也不换 endpoint**, 全部模型都走 `snap-access` 网关。

## 令牌刷新

* **只有一条**真实链路: `refresh_token` 重放 `POST /v1/oauth2/tokens`。
  (`snap-manager/v1/token/renew` 在官方代码里只有端点声明、无调用点, **不应实现**。)
* body(`x-www-form-urlencoded`): IDE 扩展 `client_id=codearts-snap`+`code_verifier=<登录时 verifier>`+`grant_type=refresh_token`+`refresh_token`;
  kernel `client_id=CodeArts_Tui`+`grant_type=refresh_token`+`refresh_token`(**无** `code_verifier`)。
* 额外头: `DPoP` + `Content-Type`(kernel 再加 `Accept: application/json`、`x-agent-user-account: <accountId 或空串>`)。
* DPoP 用**登录时同一密钥对**, `htu` = token 端点 URL, claims `{htm:"POST", htu, iat, jti}`。
* 响应处理与登录一致, 取新 AKSK 与顶层 `refresh_token`。
* ⚠️ **`refresh_token` 与签发它的 `client_id` 绑定, 且一次性轮换**:
  * `CodeArts_Tui` 携带 `codearts-snap` 签发的令牌 → `400 STS5.1806 ... invalid client id`
  * 同 `client_id` 携带已用过的令牌 → `400 STS5.1806 ... has been used`
* `client_id` **绝不能跨客户端借用**。服务端 `client_id` 不匹配时**不消耗**令牌, 但一旦成功**必须立即用新 `refresh_token` 覆盖落盘**。
  响应 `refresh_token` 为空串时沿用旧值。
* 本实现: 请求用 IDE 形态(`codearts-snap` + `code_verifier` + DPoP);
  仅非 `invalid_grant` 类失败(5xx/网络/其它 4xx)时试一次 kernel 形态;
  续期全程持 `refresh_lock` 串行; 被动续期在 `expire_at < now+60s` 触发;
  `refresh` 子命令不检查是否过期, 直接续期。
* 官方节奏(不复刻): 提前 10 分钟续期、启动 120s 首次定时器等。
* 被动失效检测(官方): 轮询 `GET {chatDomain}/v1/sessions`, `data.sessions[0].status !== 0` → 清凭证退出。本实现不复刻。

## 余额获取

* 端点: `GET {chatDomain}/snap-manager/v1/statistics/plugin`。
* 响应**没有** `{code,data}` 壳, 直接是对象: `{"metrics":[{name, package_credit_amount, package_credit_used, package_credit_remain, ...}, ...]}`。
* 余额取 `usageTotalPackageCredit` 的 `package_credit_amount − package_credit_used`(与 UI 一致)。分档: 基础包 + 赠送包。
* 已被证伪、勿再使用的来源: `opengw…/api/v1/user/tokens/balance`(福利模型额度渠道, 恒 `4000`)、
  `/v1/ops/credit/usage`(单条消息/会话成本明细)、`claim`/`confirm` 的 `totalAmount`(单个活动积分包量, 非账户总额)。

## 签到

* 端点(`base` = `policyCenterDomain` + `/PromptCenterService`; 生产 `https://snap-access.cn-north-4.myhuaweicloud.com/PromptCenterService`,
  代码里以 `chatDomain` 拼接, 两者同域; 来源: `huaweicloud.codearts-snap/out/extension.js` @ `_welfareClaimUrl=`):
  * `GET {base}/v1/ops/delivery?channel=IDE` 活动列表 → `data.items[]`
  * `POST {base}/v1/ops/claim` 领取
  * `POST {base}/v1/ops/confirm` 到账确认
* body: `claim: {"campaignId","channel":"IDE","idempotentKey":"claim_<id>_all_<ms>"}`; `confirm: {"campaignId"}`。
  扩展另一处调用点只传 `{campaignId, channel:"IDE"}`(福利面板), 其余字段由包装层补。来源: `out/extension.js` @ `this.request("/v1/ops/claim", "POST"`
* 响应: `{"code":0,"data":{"status":"CLAIMED","totalAmount":100.0,"remainingAmount":100.0,"claimedAt","expireAt"}}`。
* `data.status` 枚举 `ELIGIBLE|CLAIMED|CONFIRMED|CONSUMED`; 非 `ELIGIBLE` 直接返回, 不重复领取。
* 领取后须立即 `POST /v1/ops/confirm`, 再 `GET delivery` 刷新。
* ⚠️ **认证只需 AKSK 签名 + `Agent-Type: PromptCenter`**, 不需要 `x-auth-token`(商业版本来就空串)。
  缺 `Agent-Type` → `400 {"error_code":"TM.00001001"}`。
* ⚠️ **与 benefit-service 相反, 这里 query 必须参与签名**: `channel=IDE` 要编码进 canonical query, 否则 `401 APIG.0301 verify ak sk signature fail`。
  不签名只用 `x-auth-token` → `401 x-auth-token not found`。
* 「100 积分」是服务端 `displayConfig` 下发的活动配置, 不在客户端静态资源里。
* 积分**次日同一时刻过期**(`expireAt` = `claimedAt` + 24h); 次日 `claimable` 重新为 `true`。
* benefit-service 的 `/api/v1/benefit/claim` **不是签到**, 是福利模型渠道的加载开关, 与积分/签到无关。

## 异常响应

### 业务错误码

* `4000` 请求参数错误; `4003` 账号被禁用; `4004` 权益不存在/已过期; `4005` 模型不受支持;
  `4007` Provider not allowed for your group; `4291` 配额超限/月度 token 超限 → 映射 **402**;
  `5000` 服务不可用。

### 流内错误

* 成功判定: AKSK 分支 chunk 含 `error`/`error_code`/`error_msg` 任一键即错误; token 分支仅看 `error` 键。
* ⚠️ chat 上游**没有** `error_code === "0000"` 校验, `0000` 只用于 benefit-service 响应。
* 首 chunk 特殊拦截(前 512 字节): 含 `TM.00020005` → 403/400 租户冻结;
  含 `ModelArts.81101`/`81111`/`81114`/`BusyException` → 上下文超长则**保留原响应**, 否则 429。
* 内容安全 `TM.00001054`/`desensitized: true`: 官方只**弹提示**, 不裁剪、不终止流。

### 限流与重试

* 限流维度 `RPM`/`RPH`/`RP6H`/`RPD`/`TPM`/`TPH`/`TP6H`/`TPD`; 退避 `min(5000·2ⁿ, 60000)` 或 `min(2000·2ⁿ, 30000)`。
* 重试判定: `429`/`"406"` 可重试; `407` 在 `attempt < 3` 时重试; `x-session-retry >= 3` 停止;
  响应头含 `need-switch-model` → 建议换模型。
* 本实现额外处理 `TM.00001041`(并发会话满): HTTP 400 时每 10s 重试, 最多 180 次(30 分钟); 流内出现则不自动重连。

### 传输加密不复刻

* 官方 chat 请求/响应体走 SM4-GCM(ECDH P-256 协商 + 每 chunk 独立加密), 由头 `X-Encrypt-Capable: sm4-gcm` 触发; 失败时明文回退。
  仅 `/api/v2/chat/completions*` 走加密, 协商端点 `POST {chatDomain}/api/v1/security/key-exchange`(豁免, 不加密)。
  响应体加密时回 `X-Encrypt-Algo: sm4-gcm`。来源: `resources/app/out/...` @ `vtt=["/api/v2/chat/completions"]`、`Sy={enabled:!0,sm4:{...keyExchangePath:"/api/v1/security/key-exchange"...}}`
* 本实现走明文分支, 不发 `X-Encrypt-Capable`, 实测明文 POST 正常返回 SSE。
