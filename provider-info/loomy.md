# Loomy 客户端协议

> 只记录结论, 不记录分析过程。
> 每条结论标明来源: `<模块名/包名>` + `@ "<可搜索锚点>"`; 抓包/实测结论写 `来源: 抓包` / `来源: 实测`。

* 文档更新日期: 2026-12-08(2.0.0 解包 + 实测)
* 版本(安装包文件名里): `2.0.0`
* 解包方式: 绿色版 zip 直接解(`resources/app/` 为源码 JS, 非 asar)
* 最新版客户端获取方式: 无独立版本接口, 请求 `GET https://loomy.xunfei.cn/api/download?platform=win` 看 302 `Location` 里的版本号; Windows x64 绿色版 zip `https://loomy.xunfei.cn/api/download?platform=win&variant=secondary`(302 到 `https://static-res.xfinfr.com/loomy/win/Loomy-2.0.0-win-x64.zip`), 安装版 `.../Loomy-Setup-2.0.0.exe`
* 发布配置: `resources/loomy-release.json`(`schema:5`), 关键字段 `authProtocol:"workspace"`、`workspaceBaseUrl:"https://loomy.xunfei.cn"`、`modelBaseUrl:"https://loomyad.xunfei.cn/api/v1"`、`nexus.gatewayUrl:"wss://dispatch-nexus.xfinfr.com/ws/loomy"`。来源: 解包

## 登录

> 2.0.0 换成了 **workspace 协议**(`authProtocol: "workspace"`), 旧的 `account.xfinfr.com`
> 签名网关已被新客户端整包弃用(`sendMsgCode`/`SDK-HMAC` 在 2.0.0 里 0 命中)。
> 但旧网关**仍在线可签**, 见本节末尾。

### workspace 协议(2.0.0 客户端)

* 基址 `workspaceBaseUrl = https://loomy.xunfei.cn`, 路径前缀 `/api/workspace/`。
  来源: `release-configuration.js` @ `"authProtocol"`
* 信封: 成功 `{"success":true,"data":{...}}`; 失败 `{"success":false,"code":"<大写码>","error":"<中文>"}`。
  失败时 HTTP 码也是 4xx(`401/404/409/429`), **不再有恒 200 的信封**。
  来源: `adapters/auth/workspace-client.js` @ `"payload?.success !== true"`
* 鉴权头: **`token: <session>`**(实测 `Authorization: Bearer` 也接受)。
  `adapters/auth/workspace-fetch.js` @ `"headers.set('token', account.session)"` 里显式
  `headers.delete('Authorization')`, 说明官方只认 `token`; 两者同发最稳。
* 登录态失效统一下发 `401` + `code:"UNAUTHENTICATED"`(`auth/me`/`auth/profile` 走该码即判失效)。
  来源: 实测
* 常用端点(`AuthClient` 会再拼一层 `auth/`):
  来源: `adapters/auth/auth-client.js` @ `"this.request('auth/${route}'"`
  * `GET auth/me` → `{userId, phone, maskedPhone, loggedInAt}`(实测 `phone` 可能为空串)
  * `GET auth/profile` → `{nickname, headpic, sign}`(headpic 是 http 明文域名)
  * `POST auth/logout`
  * `POST auth/model-session` → 换 Core 的模型会话(本实现不用)
  * `POST auth/sms-challenges` body `{phone, purpose:"sms_login"}` → `{challengeId, verificationUrl, claimToken, expiresAt}`
  * `POST auth/sms-challenges/{id}/status` body `{claimToken}` → `{status:"pending|verifying|verified|failed|cancelled|expired", expiresAt}`
  * `POST auth/sms-challenges/{id}/cancel` body `{claimToken}` → `{}`
  * `POST auth/sms-code` body `{phone, challengeId, claimToken}` → `{messageId, expiresIn:300}`
  * `POST auth/login` body `{phone, code, messageId}` → 用户对象(**成功时同时 Set-Cookie `loomy_web_session`**)
  * `POST auth/wechat/login/start`、`POST auth/wechat/login`、`POST auth/wechat/login/sms-code`、
    `POST auth/wechat/login/bind-phone`(微信扫码, 需人工, 本实现不接)
    来源: `application/auth-service.js` @ `"wechatLoginBindPhone"`
* ⚠️ **短信登录被极验挡在第一步**: `sms-code` 必须先过 `sms-challenges` 的
  `status == "verified"`, 否则回 `409 CAPTCHA_REQUIRED`(无 challenge)/
  `409 CAPTCHA_RESTART_REQUIRED`(challenge 存在但未验证)。
  验证页是 `{workspaceBaseUrl}/api/workspace/auth/sms-verification#challengeId=<>&pageToken=<>`,
  靠 Electron 窗口渲染, **无法在 CLI 里自动完成**。
  来源: 实测 + `adapters/auth/workspace-sms-verification.js` @ `"resolveSmsVerificationUrl"`
* 结论: 2.0.0 的短信登录链(极验)不适合无人值守实现; 本项目登录继续走下面的旧签名网关。

### 旧签名网关(仍在线, 本项目在用)

* 短信验证码登录, 三步。走讯飞统一账号网关(`https://account.xfinfr.com`)。来源: 实测
* 该网关在 2.0.0 客户端里已完全消失, 但**服务端没下线**: 带合法 `SDK-HMAC-SHA1` 签名请求
  `POST /userinfo/query/baseInfo` 会正常回业务码(假 session → `020002`), 不带签名才回裸 `401`。
  来源: 实测 + 项目内 `loomy::account::live::live_签名与鉴权`
* 旧网关签发的 `session`(32 hex)与 workspace 协议**共用**——把它放进 `token: <session>`
  请求头, `GET /api/workspace/auth/me` 回同一个 `userId`。来源: 实测
* `base` 固定为 `{appid:"GM3LOOMY", modelid:"Web", version:"1.0.0", devid:"web", ua:"Loomy|Desktop|Electron|macOS", traceid:<32 hex>}`。
* 步骤:
  1. `POST /login/phone/sendMsgCode` body `{base, param:{ccode:"86", phone, expire:300}}` → `data.msgid`(32 hex)
  2. `POST /login/phone/checkCode` body `{base, param:{ccode:"86", phone, mcode, msgid, expire:1209600}}`
     → `data.session`(32 hex) + `userid` + `expireTime`
  3. `POST /userinfo/query/baseInfo`(带 session) 验证
* 失效码 `020002` 与 `100002`, 均需重新登录。
* 签名 `SDK-HMAC-SHA1`, `Authorization: SDK-HMAC-SHA1 Access=<AK>, SignedHeaders=<h1;h2;...>, Signature=<base64>`。
* 待签串 9 行(`\n` 分隔): `METHOD / escapedPath / escapedQuery / Content-MD5 / Content-Type / Date / Nonce / (空) / (空)`。
* 方法大写; 路径与 query 按 RFC3986 转义, 并额外把 `! ' ( ) *` 转成 `%21 %27 %28 %29 %2A`;
  `Date` 为 RFC1123 GMT, `Nonce` 为 32 hex; 参与签名的头须同时出现在 `SignedHeaders` 与请求头。
* 令牌 `session` 明文串, 有效期 **14 天**。AK/SK 自客户端 `.env.prod` 解出。
* 仅实现手机号 + 短信验证码; 微信扫码需人工, 不实现。

## 模型列表

* 主端点(本项目在用): `GET https://loomyad.xunfei.cn/api/v1/models`。
* 头: `Authorization: Bearer <session>` + `token: <session>`(两者各自单独都能生效, 同发最稳)。
* 响应 `data[]` 关键字段: `id`/`name`/`type`(`chat` 或 `image`)/`protocol`(`openai_chat`)/
  `context_length`/`max_output_tokens`/`reasoning_efforts[]`/`default_reasoning_effort`/
  `is_default_model`/`is_default_small_model`/`capabilities.{reasoning,vision,function_calling,input_modalities}`。
* 实测(2026-12-08) 12 条: `spark-x2.6`、`deepseek-v4.1-flash-1017`、`Hy4-Flash`、`GLM-5.3-Flash`、
  `qwen3.8-flash`、3 个 `seedance-*`(type 仍标 `chat`)、3 个文生图(`type:"image"`)、`auto`。
* 该端点**没有**倍率/价格字段。
* 第二条等价路径: `GET https://loomy.xunfei.cn/api/workspace/models`(`token:` 头, workspace 信封
  `{"success":true,"data":[...]}`)。内容与上面同源, 但**少 `auto`、多价格字段**:
  `display_multiplier`(倍率)与 `token_pricing.{input_points_per_million_tokens,
  output_points_per_million_tokens,cached_input_points_per_million_tokens,rounding}`。
  来源: 实测 + `adapters/models/*`
* 只保留 `type == "chat"`: `image` 模型经 `/chat/completions` 转发必然 404「该模型暂未开放」。
* `auto` 保留(合法 chat 路由模型, 但没有 `capabilities`)。
* 无倍率字段。

## 对话

* 端点: `POST https://loomyad.xunfei.cn/api/v1/chat/completions`。
* 对话侧是**标准 OpenAI 兼容协议**: 收发均为 OpenAI 语义, `messages`/`tools`/`tool_choice` 逐项生效。
  来源: 实测
* 头: `Authorization: Bearer <session>` + `token: <session>` + `Content-Type: application/json`。
  `traceparent`/`ChatId`/`MsgId`/`loomy-version` 均非必需。
* 请求体: `model`(目录 `id` 原值)/`messages`/`stream`(恒 `true`, 非流式下游聚合)/`tools`/`tool_choice`。
* 纯文本 `content` 为字符串; 含图片时为内容数组 `{"type":"image_url","image_url":{"url":"data:image/png;base64,..."}}`。
* tool 消息 `content` 是工具结果字符串, 必带 `tool_call_id`。
* 四种 `tool_choice` 均生效, 无需降级; `auto` 时不发送该字段。
* 思考强度(`reasoning_effort`): 上游支持 `none/low/medium/high/xhigh` 五档并逐档生效,
  本项目不转发该字段, 保持上游默认档位。
* 图片输入仅对 `capabilities.input_modalities` 含 `image` 的模型有效; `spark-x2.6` 无视觉能力,
  发图回 HTTP 400, 不做前置拦截。
* 响应为纯 `data:` 帧(无 `event:` 行), 标准 OpenAI chunk, 末尾 `data: [DONE]`。
* 工具调用后续分片的 `id`/`name` 是**空串**(等价缺失), 不可覆盖已累积值。
* `usage` 额外带 `points_consumed`, 本项目忽略。
* **缓存命中会下发**: 前缀足够长且重复时, `usage` 多出 `prompt_tokens_details:{cached_tokens:N}`;
  未命中时该字段**直接缺失**(不是回 0)。本实现由 `core::chunk::parse_usage` 通用解析, 无需供应商侧特殊代码。
* `finish_reason` 实测出现 `stop`/`length`/`tool_calls`。
* 路由模型 `auto` 会转发到具体模型, 响应里的 `model` 是真实模型名。
* 倍率: 上游模型目录无倍率字段, `ModelInfo::rate` 恒为 `None`。

## 令牌刷新

* **无**。`session` 固定 14 天有效, 过期只能重新登录。`Provider::refresh` 返回 `Unsupported`。
* 依据(客户端 0.9.39 静态核对): 账号网关全部 18 个端点里没有任何刷新/续期/延期接口;
  会话变更只有三个入口(短信/密码/微信登录), 全部需要用户参与。
* `expire` 只在登录时作「请求多久的会话」传给上游, 不存在用旧 session 换新 session 的调用。
* 客户端对失效唯一处理是清 session 并跳回登录页, 佐证服务端不提供续期能力。
* 模型侧 `/api/v1` 的端点亦无刷新接口; 唯一带 refresh 语义的是 `athena-connect` 的
  `device_token`(设备绑定凭证), 与账号 session 无关。
* 2.0.0 补充: workspace 侧 40 余个路由(`auth/*`、`points/*`、`team/*`、`wechat/*`)亦无续期端点;
  `auth/model-session` 是**换 Core 用的模型凭证**(要求 `expiresAt` 有效, 过期即报
  「请重新登录」), 不是 session 续期。来源: `electron/auth-handlers.js` @ `"validateCredential"`
* 结论: 本项目对 loomy 只能做「失效探测 + 提示重新登录」, 不能自动续期。

## 余额获取

* 端点: `GET https://loomyad.xunfei.cn/api/v1/points/balance`。
* 响应 `{"code":"000000","data":{"balance":6000,"dailyBalance":4981,"availableBalance":10981}}`。
* `availableBalance` = 永久积分 + 当日剩余额度, 对外展示用这个。
* 该端点只认小写 `token` 头, 只发 `Authorization: Bearer` 会回 `100002 缺少 token`。
* workspace 等价路径: `GET /api/workspace/auth/points-summary` → `data.{permanent, daily,
  dailyCheckIn{status,amount,businessDate,resetsAt}}`, 与上面 `balance`/`dailyBalance` 同值。
  来源: 实测
* 流水: `GET /api/workspace/points/records?pageNo=&pageSize=&direction=debit|credit
  [&granularity=chat|msg|purpose][&recordType=all|earned|consumed]` → `data.{balance,dailyBalance,
  total,list[]}`, `list[]` 含 `direction`/`points`/`source`(如 `pet_work_reward`)/`createdAt`(秒)。
  来源: 实测

## 签到

* 本项目用「宠物打工」(`/pet-work*`, 走 `loomyad`)。
* 2.0.0 另有一条 workspace 侧的真·每日签到, 免费发固定积分(当前 5000/天):
  * 资格: `GET /api/workspace/auth/points-summary` 的 `data.dailyCheckIn` →
    `{status:"available|claimed", amount, businessDate, resetsAt}`
  * 领取: `POST /api/workspace/points/daily-check-in` body `{"businessDate":"YYYY-MM-DD"}`
    → `data.dailyCheckIn` 更新为 `status:"claimed"`(重复领仍回 200 + `claimed`, 幂等)
  * 该路径**只接受 POST**(GET 回 404), body 缺 `businessDate` 回
    `400 {"success":false,"code":"INVALID_REQUEST","error":"积分请求参数无效"}`。
  * 领取接口带 `X-Loomy-Reward-Verification` 头(风控要求时), 客户端在
    `FREE_REWARD_VERIFICATION_REQUIRED` 后走 `points/reward-verification/verify` 补验证;
    本项目未接入该链路。来源: `adapters/auth/workspace-fetch.js` @ `"REWARD_GRANTS"`
* 「宠物打工」语义与签到等价, 现阶段两条并存, 本项目保留宠物打工。

### 宠物打工(pet-work)

* 端点:
  * `GET /pet-work` → `data:{businessDate, config:{configVersion, dailyMaxPoints, tiers[]}, status}`
  * `POST /pet-work/rewards` body `{"businessDate","configVersion","reachedTierId"}` → `data:{granted, duplicate, grantedPoints, ...}`
* 服务端**不校验**本地打工分数, 直接申请任意合法 `tierId` 都会发分。
* 每档每天只领一次, 重复申请回 `duplicate: true` + `grantedPoints: 0`。
* 档位奖励 `tier_1/2/3 → 200/300/500`, 累计受 `dailyMaxPoints`(1000)封顶。
* **必须按档位升序逐个申请**才能拿满 1000; 只申请 `tier_3` 只拿 500。

## 异常响应

* workspace 路由(`*.xunfei.cn/api/workspace/*`)是**另一套信封**, 且失败带 4xx 状态码:
  `{"success":false,"code":"UNAUTHENTICATED|NOT_FOUND|INVALID_REQUEST|CAPTCHA_REQUIRED|
  CAPTCHA_RESTART_REQUIRED|SMS_CODE_REQUIRED|SMS_RATE_LIMITED|DESKTOP_SESSION_EXPIRED|
  FREE_REWARD_VERIFICATION_REQUIRED","error":"<中文>"}`。
  `401` 一律表示登录态失效。来源: 实测 + `adapters/auth/workspace-client.js`
* 模型/积分侧(`loomyad`)信封形态:
  * `/points/*`、`/pet-work*`、`/models` 恒 HTTP 200 + `{"code","desc","data"}` 信封, `code != "000000"` 即失败。
  * `/chat/completions` 认证失效 → **HTTP 200** + `{"code":"100002","desc":"登录已失效"}`(非 SSE)。
  * `/chat/completions` 参数错误 → HTTP 400 + `{"error":{"message":"请求参数错误","type":"invalid_request_error"}}`。
  * `/chat/completions` 模型未开放 → HTTP 404 + `{"error":{"message":"该模型暂未开放"}}`。
* ⚠️ 认证失效的 `content-type` 是 `application/json` 而非 `text/event-stream`,
  须在 SSE 解码前按 content-type 拦一层。
* 错误码:
  * `020002` session 无效 → Authentication(先探测)
  * `100001` 请求参数错误 → InvalidRequest
  * `100002` 登录已失效 → Authentication(先探测)
  * `100003`/`100005` 积分不足/请求过于频繁 → RateLimit
* ⚠️ **`100002` 存在假阳性**: 限流/风控时对话接口也回该码, 与真正登录态失效无法从响应体区分。
  对话接口收到该码时, 再用**只带 `token` 头**的 `GET /models` 探一次:
  * 探测成功 → 凭证没坏, 按**限流**处理(下游 429)
  * 探测也回 `100002`/`020002`/`200003` → 确实需重新登录(下游 401)
  * 探测失败/超时/其它码 → 保守保持 401
* `desc` 含「缺少」的 `100002` 是请求构造问题, 不探测, 直接 502。
