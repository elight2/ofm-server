# 商汤小浣熊(Raccoon Work)客户端协议

> 只记录结论, 不记录分析过程。
> 每条结论标明来源: `<模块名/包名>` + `@ "<可搜索锚点>"`; 抓包/实测结论写 `来源: 抓包` / `来源: 实测`。

* 文档更新日期: 未知
* 版本(安装包文件名里): `1.2.6`
* 解包方式: 解包 JS(主进程 `build/electron/main/` + 渲染层 chunk)
* 最新版客户端获取方式: 版本查询 `GET https://xiaohuanxiong.com/download/catalog` → `options[id=windows-x64]`(含 `version` + `url` + `checksum`); 当前 Windows x64 直链 `https://sta-volc.xiaohuanxiong.com/office-agent/win/商汤小浣熊-1.2.6-x64.exe`

## 登录

* 采用 **loopback 兼容登录**(1.2.0 新增): 本地起一次性 HTTP 服务收回调 code, 再换 token。
  来源: 抓包
* 主站与全部 API 基址: `https://xiaohuanxiong.com`。
* 流程:
  1. `listen(0,'127.0.0.1')`, 回调路径 `/auth/callback`, `state` = 32 字节随机数的 64 位小写 hex
  2. 打开授权页 `https://xiaohuanxiong.com/authorize?login_source=desktop&appname=<appName>
     &desktop_callback=loopback&redirect=http://127.0.0.1:<port>/auth/callback&state=<64hex>`
  3. 浏览器回连 `127.0.0.1:<port>/auth/callback?code=xxx&state=xxx`
  4. `POST https://xiaohuanxiong.com/api/web/auth/v1/login_with_authorization_code`
     body `{"authorization_code":"<code>"}` → `{code:0, data:{access_token, refresh_token, office_identity, ...}}`
* `desktop_callback=loopback` **必需**, 否则网页走深链。
* 回调服务端严格校验: `Host == 127.0.0.1:<port>`、`remoteAddress == 127.0.0.1`、仅 `GET`、
  `Origin` 若存在须等于授权页 origin、`Sec-Fetch-Dest` 若存在须为 `document`、
  query 只允许 `code`/`state` 各一个、`state` 须 `^[a-f0-9]{64}$` 且 timing-safe 相等、
  code 非空且 ≤4096 字节、单次消费(重复 → 409)、超时 300s。
* 授权码失效回 `code:200035`(`AUTHORIZATION_CODE_NOT_FOUND`), 且是 **HTTP 400** 而非 200 信封。
* 令牌: `access_token`/`refresh_token`/`office_identity`。`office_identity` 为 `personal` 或组织码;
  **非 personal 时所有请求须带 `X-Org-Code`**。
* 实测两者是**同一 JWT**(同 `jti`、同 `exp`), 有效期 30 天。
* 只用 loopback 兼容登录; 深链需 OS 注册协议(服务器收不到), 短信需滑块验证码, 均不实现。

## 模型列表

* 端点: `GET https://xiaohuanxiong.com/api/web/llm/v2/model_catalog`。
* 头: `Authorization: Bearer <token>` + `X-Org-Code: <org>`(非 personal 时)。
* 响应: `{code:0, data:{categories:[{type:"chat", default_model, models:[{name, description, tags[], visible,
  params:{context_window, max_tokens}, billing_multiplier, billing_effective_multiplier,
  billing_status, billing_status_note, billing_discounts[]}]}]}}`。
* `code` 必须为 0; 只取 `categories[].type == "chat"`, 按 `name` 去重(保留首个)。
* `visible == false` 才过滤, **字段缺失视为可见**。
* `context_window` 兼容 `params.context_window` 与顶层; `default_model` 不在列表内则退化为第一个。
* 倍率取 **`billing_effective_multiplier`**(已计入折扣), 注意 `Some(0.0)`(限免)不等于 `None`。
* 响应里**没有** `points_multiplier` 字段, 只有 `billing_*` 系列。

## 对话

* 端点: `POST https://xiaohuanxiong.com/api/web/llm/v2/chat/completions`(标准 OpenAI 兼容)。
* 身份靠请求头而非 UA(该端点不校验 UA)。
* 头: `Content-Type: application/json` + `Authorization: Bearer <access_token>` +
  `X-Raccoon-Language: zh` + `X-Org-Code`(非 personal) + `X-Client-Platform: desktop-linux`(仅 desktop/v1 端点必需) +
  `X-Client-Version: v1.2.0` + `X-Client-Device-ID: <32hex>`。
* 请求体**标准 OpenAI Chat Completions 原样**。
* 模型名用目录里的 `name`(如 `sn-glm-5-3`)。
* 纯文本 `content` 用字符串; 含图片时为内容数组 + `image_url` + `data:` URL。
* 图片按**请求体字节**限制 10MB, 超限 HTTP 413。
* 视觉能力判定: 目录 `tags` 含 `vision`(上游可能是 `image`/`image-understanding`, 需归一)。
* 输出上限取目录 `params.max_tokens`。
* `tools[].function.parameters` 保持**对象**(不是字符串)。
* `tool_choice` 原样透传(四种取值均生效); 未指定/`"auto"` 时不发送该字段。
* 思考强度 `reasoning_effort`: `low`/`medium`/`high` 是真实枚举(`low` 可完全抑制思考),
  其余取值被当默认。本项目不发送, 保持上游默认。
* 必须忽略(不发送): `n`/`logprobs`/`logit_bias`/`seed` 等采样细节(取决于上游网关, 官方不显式传)。
* 非流式由下游聚合。
* 响应为标准 OpenAI SSE: 纯 `data:` 帧(无 `event:` 行), 末尾 `data: [DONE]`。
* 首帧 `delta:{"role":"assistant"}`; 正文 `delta.content`; 思考 `delta.reasoning_content`。
* 工具调用 `delta.tool_calls[{index,id,type,function:{name,arguments}}]`,
  **首帧给 `id`+`name`, 后续分片给 `id:""`/`name:""` + arguments 片段**(空串等同缺失, 不可覆盖首帧值)。
* `finish_reason`: `stop`/`tool_calls`。
* usage 独立一帧: `{prompt_tokens, completion_tokens, total_tokens,
  completion_tokens_details:{reasoning_tokens}, prompt_tokens_details:{cached_tokens}}`。
* ⚠️ **不存在的模型名不报错**: 上游用默认模型兜底作答(HTTP 200 + 正常内容), 无法据模型名校验。
* 发起方: 官方由 `box-agent-acp`(Python)发起, 主进程只下发 `api_base`/`api_key`;
  本地 relay(`dist/electron/main.cjs`)是受限版本(单一 model、`tools` 必须为空), **不可照抄**。

## 令牌刷新

* 端点: `POST https://xiaohuanxiong.com/api/web/auth/v1/refresh` body `{"refresh_token":"<rt>"}`
  → `{code:0, data:{access_token, refresh_token}}`。
* 提前量 300s(`TOKEN_REFRESH_WINDOW_SECONDS`)。
* ⚠️ **响应可能原样返还同一 token**(未临近过期时 `exp`/`jti` 不变), 故**不可用"token 是否变化"判续期成功**,
  只按 `exp` 判断。`refresh_token` 自身过期只能重新登录。
* 端点对 IAM token 不报错, 但服务端**不会重新签发**(至少 30 天有效期内不会)。
* IAM 登录磁盘上**根本没有 `refresh_token`**(主进程账号模块在签发时就把 IAM token 的 refresh_token 丢掉)。
* `iam/confirm` 不是续期接口: 只确认「设备/会话仍需二次确认」, 返回 `{code:0}` 但**不返回任何 token**。
* 本项目仍应继续调 `/refresh`(将来若服务端改为真轮换, 能自动受益), 但不要指望它延长期限。
  `Provider::refresh` 返回 `Unsupported`, 不对外暴露独立刷新命令; 内部用前自动续期保留。

## 余额获取

* 端点: `GET https://xiaohuanxiong.com/api/web/points/v1/balance`。
* 头: `Authorization: Bearer <token>` + `X-Org-Code: <org>`(非 personal 时)。
* 响应: `{code:0, data:{available_points, daily_points, monthly_points, reward_points,
  topup_points, topup_frozen, ...}}`。
* 对外展示取 `available_points`。消耗顺序: 每日额度 → 每月额度 → 奖励积分 → 加油包。
* ⚠️ **余额接口不带任何到期字段**, 到期信息只能从账单 `expire_at` 取。

## 签到

* 无传统签到端点, 用**登录领取**端点。
* 端点: `POST https://xiaohuanxiong.com/api/web/mobile/v1/login/points/grant`。
* 头: `X-Client-Platform: app-android` + `X-Client-Version: v1.1.0`(无请求体)。
* 响应: `{code:0, data:{granted:bool, popup?:{points, display_name, source}}}`。
* 发放每日 300 分并把有效期延到 7 天; 另发移动端首登奖励 3000 分(每号一次)。
* 服务端幂等: 同日重复调用回 `granted:false`(这是**正常跳过, 不是错误**)。
* `popup.source` 枚举: `daily`/`monthly`/`old_user`/`new_user`/`desktop_login`/`mobile_login`。
* 桌面端 token 可直接调移动端端点(服务的 `aud` 仅 `xiaohuanxiong.com`, 无客户端类型绑定, 只校验 header)。
* ⚠️ **版本号必须用 `v1.1.0`**(APK 版本), 不可复用桌面版 `v1.2.0`, 否则自相矛盾。
* ⚠️ **定时刷 token/拉余额/发对话都不会触发每日发放**, 只有真实客户端登录才算「登录」。
  故不能用「定时刷新」代替签到, 必须直接调领取端点。
* ⚠️ **账单 `created_at` 不可信**: `bill_id` 前缀为 `daily_makeup:` 的是事后补记账单,
  `created_at` 恒为业务日 `00:00:00`; 只有 `bill_uuid-...` 才是真实单据。不能用 `created_at` 推断发放规律。

## 异常响应

* 通用业务信封 `{code:<int>, message:<str>, data:...}`, **HTTP 200 也可能 `code != 0`**, 必须解析业务码。
* 场景判定:
  * 授权码失效 `code == 200035`(HTTP 400) → InvalidRequest
  * 身份无效 `code ∈ [200022(orgNotExists), 200201(userNotInOrg)]` → 切回 personal 后重试
  * 登录失效 HTTP `401` → 刷新 token 后重试一次
  * 点数不足 `1000007` → RateLimit
  * 用量超限 `code ∈ USAGE_BLOCKED` 列表 → RateLimit
  * 请求体过大 HTTP `413`(`request body exceeds 10MB`) → InvalidRequest
* ⚠️ 假 code 换 token 回 **HTTP 400** 而非 200 信封, 不能只看 HTTP 状态判断。
