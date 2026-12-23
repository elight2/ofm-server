# trae 客户端协议

> 只记录结论, 不记录分析过程。
> 每条结论标明来源: `<模块名/包名>` + `@ "<可搜索锚点>"`; 抓包/实测结论写 `来源: 抓包` / `来源: 实测`。

* 文档更新日期: 2026-12-23(按最新版客户端解包复核: Linux tar.gz, 2.3.122315/3.4.42)
* 版本(安装包文件名里): `2.3.122315`
* 解包方式: Windows 包是 Inno Setup 6.4.0.1, 本机 `innoextract 1.9` 对它报
  `basic_ios::clear: iostream error`, 故改解 **Linux tar.gz**(`innoextract` 同样失败, 直接 `tar xf` / `7z x`);
  应用主体在 `resources/app/modules/ai-agent/libharness.so`(Rust 原生, 用 `strings` 读字符串)
  + `resources/app/modules/**/@byted-icube/ai-modules-chat`。
  `product.json` → `version=1.107.1`、`appVersion=3.4.42`、`tronBuildVersion=2.3.122315`、`traeVersionCode=20250325`。
  协议要点再由字符串锚点(`llm_utils_chat`/`batch_get_detail_param`/`getClientHeaders`)配合 mitmproxy 抓包确认。
* 最新版客户端获取方式: 版本查询 `GET https://api.trae.cn/icube/api/v1/native/version/trae/cn/latest` → `data.manifest.win32.versions[region=cn]`(含 `version` + `url`), 最新查询返回 `version=3.4.42` / `2.3.122315`, 与下文常量一致(2026-12-23); 当前 Windows x64 直链 `https://lf-cdn.trae.com.cn/obj/trae-com-cn/pkg/app/releases/stable/2.3.122315/win32/TRAE_CN-Setup-x64.exe`
  ⚠️ version-code 以官方客户端抓包为准: 3.4.42 抓包为 `20261217`(目录接口同样验证可拿到完整 25 模型), 已跟进。
  新 version-code 由服务端下发, 安装包里搜不到。
* 版本常量(两个 version-code 易变): `app_version` = `ide_version`(请求头) = `3.4.42`;
  登录/刷新 body 的 `IDEVersion` 也传 `3.4.42`; `buildVersion` = `2.3.122315`。
  两个 version-code = `20261217`(见「对话」)。来源: 抓包(官方客户端) + 版本查询接口 + 最新包 `product.json`
* 解包复核(2026-12-23, 2.3.122315 / 3.4.42): 路径清单与本实现用的端点一致, **无「接口版本低」证据**:
  * 官方客户端(3.4.42)的 chat 流程已换成 `create_agent_task` + `workflow/start` 等
    (`/api/agent/v3/*`, 请求体全加密), 但 `llm_utils_chat`(同一 v3 组, 同样加密)仍可用,
    本实现继续用 `llm_utils_chat`。`libharness.so` 里另有一批**未走**的新端点:
    `/api/agent/v5/{generate,invoke,compact,stop,report_traces}`、`/api/v1/chat/start_chat`、
    `/api/v1/chat/v5/start_chat`。它们只在 harness 内部新链路出现, 抓包对话**未走**。
  * `20261217` 这个 version-code 在整包(含 `libharness.so`)里搜不到, 由服务端下发,
    此处取官方客户端(3.4.42)抓包值。
    来源: `extensions/ai-completion/dist/extension.js` @ `t["x-ide-version-code"]=o.xVersionCode.toString()`,
    取值来自 `getDomainConfig(region, scope)` 的 `versionCode`。
  * UA 里的 `Chrome/142.0.7444.235 Electron/39.2.7` 在 `main.js` 只见 135/138, 属历史值但实测可用。
  * 目录 `/api/ide/v1/batch_get_detail_param`、签到 `/api/v2/ug/checkin_credits/*`、
    余额 `/api/v2/pay/ide_user_ent_usage` 都仍在用。
  * 官方客户端给请求注入普通头的主要是 `getClientHeaders()`(注入 `x-ide-version-code` 等)
    与风险头函数 `m()`(注入设备/平台头), 本实现只补齐与明文分支兼容的普通头(见「对话」请求头)。
  * `app_id` 仍是 `6eefa01c-1036-4c7e-9ca5-d891f63bfcd8`
    (来源: `out/main.js` @ `app_id:"6eefa01c-1036-4c7e-9ca5-d891f63bfcd8"`)。

## 登录

* 自动 PKCE(`S256`), `client_id` 固定 `ono9krqynydwx5`。
* 流程: 浏览器打开 `https://www.trae.cn/authorization` → 授权后跳回回调端口取授权码 → 换令牌。
  来源: 抓包
* 回调端口 `40909`(官方硬编码)。
* 授权页 query 关键项: `login_version=1`、`auth_from=trae`、`login_channel=native_ide`、
  `plugin_version=2.3.122315`、`auth_type=local`、`client_id=ono9krqynydwx5`、`redirect=0`、
  `x_app_version=3.4.42`(易变: 版本常量)、`x_app_type=stable`、`code_challenge`、`code_challenge_method=S256`。
* 回调返回的 query 直接含授权码: `authCodeInfo.AuthCode`(44 字符)+ `ExpireAt` + `ExpireDuration:600000`,
  以及 `host=https://api.trae.com.cn`。直接取 `AuthCode`, 无需再调 `GetPCAuthCode`。
* 换令牌端点: `POST <回调返回 host>/trae/api/v3/oauth/ExchangeToken`(无认证)。
  来源: 抓包
* 换令牌 body: `{ClientID, AuthCode, CodeVerifier, DeviceInfo{...}, IDEVersion:"3.4.42"}`。
* `DeviceInfo` 关键字段: `DeviceID`/`MachineID`/`PlatformCode:"IDE_PC"`/`DeviceType:"PC"`/
  `DeviceName`/`DeviceModel:""`/`ClientVersion:"3.4.42"`/`DevicePublicKey`(PEM EC prime256v1)/
  `DeviceBrand:""`/`DeviceCPU`/`OSInfo:"linux"`/`OSVersion`。
* `machine_id`(64hex)/`device_id`(数字)/`DevicePublicKey` 同源于本机一对 EC P-256 密钥,
  **必须一起持久化**, 不能每次重新生成(服务端绑定设备, `DeviceBindStatus: BOUND`)。
* `Token` 是 RS256 JWT, 载荷 `{"data":{…}}`, 有效期 **14 天**; `RefreshExpireAt - iat` ≈ 180 天。
* 存储: `token`/`refresh_token`/`refresh_expire_at`/`machine_id`/`device_id`/
  `device_private_key_pem`(须与已绑定公钥配对, 续期要用)/`checkin_device_id`(签到专用设备号, 见「签到」段)。

## 模型列表

* 端点: `POST https://api5-normal.mchost.guru/api/ide/v1/batch_get_detail_param`(明文)。
  来源: 抓包
* 必需头: `x-app-id: 6eefa01c-1036-4c7e-9ca5-d891f63bfcd8`(易变: 准入常量)。
* 请求体含 `functions` 数组(`solo_agent` 等) + `current_config_info` + `mode_type:0` + `access_type:1` 等。
* ⚠️ **准入靠请求头 `x-app-id`**: 缺失时 HTTP 仍 200, 但每个 function 回
  `{"error_code":2001,...}`, 响应仅 ~1.5KB。**必须显式检查 `error_code`**, 只看状态码会静默得到空模型列表。
  与对话接口差异: 对话把同一值放 body `app_id`, 本接口放请求头。
* 解析: 取 `function == "solo_agent"` 且 `usage == "chat_completion"` 的条目;
  过滤 `is_invisible_to_user != true`(缺失视同 false)。
* ⚠️ `is_invisible_to_user=true` **不表示不可用**, 只是不在官方 UI 展示; API 层仍可调用。
* 名字三层: 目录 `config_name` 小写 / 显示名混合大小写 / 内部 `model_name` 带 `__dev` 后缀。
  **请求侧用 `config_name`**, `/v1/models` 以 `config_name` 为 id。
* `display_contact_config` 与 `extra_config` 都是**字符串化 JSON**, 需二次解析。
* 倍率: `display_contact_config.consumption_rate.data.rate`; 上下文: `context_window_tokens.dev`。
* 同一 `config_name` 可能有多套 `model_detail_list`(`__dev` 默认 / `__max` 大上下文),
  `max_tokens` 上限按 `__max` 记。

## 对话

* 端点: `POST https://api5-normal.mchost.guru/api/agent/v3/llm_utils_chat`。
  请求体**必须加密**(见「请求体加密」): 明文 JSON → `400 {"error":"base64 decode failed"}`,
  base64(明文) → `400 {"error":"crypto decrypt failed"}`。
  来源: 抓包 + 实测
* 上游是 trae **私有协议**, 不是 OpenAI 语义: `messages[].content` 为对象数组,
  `tools[].function.parameters` 需字符串化, `tool_calls` 键名为 `function_call`。

### 请求头

* `user-agent: TraeClient/TTNet`(**强制, 准入标签**): 换其他 UA → HTTP 200 + 流内 `event:error code:4011`(限流)。
* `authorization: Cloud-IDE-JWT <jwt>`(强制): 缺失 → `401 {"code":1001}`。
* `x-app-version` + `x-app-version-code` + `x-ide-version` + `x-ide-version-code`(四者齐全):
  缺任一 → `400 expr_path=app_version_code`。版本常量: `x-app-version` = `x-ide-version` = `3.4.42`,
  两个 version-code 均为 `20261217`(易变: 版本常量)。来源: 抓包(官方客户端) + 目录接口实测。
  ⚠️ version-code 是**模型目录与新模型可用的闸门**(实测): 传 `20260212`/`20260301` 只回 6 个旧模型,
  且 `deepseek-v4.1-flash` 对话报 `4001`; 传 `20261217` 回完整 25 个可见模型且对话正常。
  ⚠️ **不要用 `product.json` 的 `traeVersionCode=20250325` 替换**: 那是旧值, 会退化成旧模型集合。
  新 version-code 只能靠官方客户端抓包拿到(服务端下发, 安装包里搜不到)。
  要随客户端版本一起更新这两个值, **不要只改其中一个**。
* `x-device-type`、`x-os-version`、`x-device-cpu`(设备指纹三头): **必须取运行时真实值**,
  与登录上报的设备信息同源(`x-device-type` = 当前系统 `linux`/`windows`/`mac`,
  `x-os-version` = `/etc/os-release` 的 `PRETTY_NAME` 或 Windows 注册表 ProductName,
  `x-device-cpu` = CPU 厂商 `Intel`/`AMD`/…, 由官方客户端 `hst()` 同算法从 CPU 型号解析)。
  ⚠️ 曾误改为硬编码 Windows 值(`windows`/`Windows 11 IoT Enterprise LTSC 2024`/`Intel`),
  与 Linux 登录的设备绑定冲突, 对话被上游按限流拒绝(`event:error code:4011`, 即 429);
  改回运行时真实值后恢复。`machine_id`/`device_id` 仍用凭证里的登录绑定值,
  **绝不能照抄抓包值**(会与 JWT 设备绑定校验冲突)。
* 官方固定头(与官方客户端 3.4.42 抓包对齐): `x-ide-version-type: stable`、`package-type: stable_cn`、
  `app-version: 3.4.42`、`x-user-region: CN`、`x-harness: 1`、
  `x-ide-token: <同 authorization 的 JWT>`、`x-lgw-req-sdk-type: 3`、`x-ss-dp: 787976`、
  `x-ahanet-timeout: 86400`、`x-bridge-transport: aha`、`x-agent-host-type: 0`、
  `x-trae-exec-review-capability: exec_review_v1`、`x-request-id: req_<uuid>`、
  `x-requested-at-ms: <毫秒时间戳>`、`x-tt-trace-id: 00-<32hex>-<16hex>-01`。
  官方**不发** `x-device-brand`(早期旧客户端有, 已删)。
* 加密三头(**/api/agent/v3/* 必带**, 缺 → `400 x-request-pin or x-requested-at is empty`):
  `x-request-pin`(16 hex = 8 字节随机 pin)、`x-requested-at`(十进制秒)、`x-requested-at-ms`(毫秒)。
  见「请求体加密」。
* 追踪三头共用同一 trace id: `traceparent: 00-<32hex>-<16hex>-01`、
  `x-custom-trace-id: <32hex>`、`x-flow-traceparent: 04-<32hex>-<16hex>-01`(抓包验证)。
* `x-machine-id`/`x-device-id` 不强制, 用凭证里的登录绑定值(同上, 不照抄抓包)。
  `accept: */*` 照抄官方。

### 请求体加密(`/api/agent/v3/*`)

官方客户端(3.4.42, `libharness.so` `0x11d64ae0` 附近)对所有 `/api/agent/v3/*`
(`llm_utils_chat` / `create_agent_task` / `workflow/start` / `query_history_state` /
`commit_toolcall_result` / `sync_history_state` 等)的请求体做 **AES-256-GCM** 加密;
`/api/ide/v1/*`(目录、get_client_config)仍明文。来源: 逆向 + 运行时打点 + 抓包解密验证。

* 主密钥 32 字节固定(代码里叫 `BASE_KEY`):
  `6195f24ca4d430f8a4833de7db8dac37d148a084e7464a351ffa68585c16b955`。
* 每请求随机 8 字节 `pin`; 实际 key = `BASE_KEY` 前 8 字节与 `pin` 逐字节 XOR(后 24 字节不变)。
  `x-request-pin` = `pin` 的小写 hex。
* 12 字节随机 nonce。
* **AAD = `x-requested-at` 头的字符串值**(十进制秒数)。
* 请求体 = base64 标准带填充( `nonce`(12) || ciphertext || tag(16) )。
* `x-requested-at-ms` 为同一秒的毫秒数。
* 参考实现: `src/providers/trae/crypto.rs`(带真实抓包向量单测)。
* 实测验证: 把官方原请求的密文用该规则解开后重加密(换新 pin/nonce/时间)可 200 SSE;
  明文体、base64(明文) 均被拒。
* ⚠️ 陷阱: 若 HTTP 库便捷 JSON 方法又手动设 `content-type`, 会发两个 `Content-Type` 头,
  上游报 `400 expr_path=app_id`(**报错字段误导, 真实原因是重复头**)。必须手动序列化后只设一次头。

### 请求映射

* `model` → `model` + `config_name` 同值(剥供应商标识前缀); 大小写按目录 `config_name`。
* 必填: `app_id: "6eefa01c-1036-4c7e-9ca5-d891f63bfcd8"`(易变: 准入常量)。
* 必填: `function: "solo_agent"`(**模型准入闸门**, 不是可选装饰; 官方值看不到因体密文)。
* 必填: `usage` 字段(非空)。**缺 `usage` → HTTP 200 + `event:error code:4011`(限流文案, 实为准入)**;
  带任意非空值(官方标题生成用 `title_generation`, 本实现用 `chat`)则正常。来源: 实测(2026-12-23)。
* `stream` 恒 `true`(非流式本地聚合)。**`stream:false` 上游不支持**: 仍回 `text/event-stream` + 同样 SSE 帧。
* `messages[].role:user` → `{role:"user",content:[{type:"text",text:"…"}]}`(**不能**是字符串)。
* 图片 → `content[]{type:"image_url",image_url:{url}}`; `url` 支持外链与 `data:` URL。
  ⚠️ `image_url` 必须是**对象**(`LLMRawMessageImageUrl` 类型); 传字符串或 `{type:"image",url:…}` 均失败。
  外链不可达时流内回 `3003`。
* `role:system` → `{role:"system",content:[{type:"text",text:"…"}]}`, 实测被上游消费。
* assistant + tool_calls → `content:[]` + `tool_calls:[{id,type:"function",function_call:{name,arguments}}]`。
* `role:tool` → `{role:"tool",tool_call_id,name,content:[{type:"text",text:"…"}]}`。
* `tools[].function.parameters` **必须字符串化 JSON**(对象会报 unmarshal 错误)。
* 必须忽略(不转发): `temperature`/`top_p`/`top_k`/`min_p`(宽松绑定不生效);
  `presence_penalty`/`frequency_penalty`/`logit_bias`/`logprobs`/`seed`/`stop`/`n`/
  `response_format`/`modalities`/`audio`/`stream_options`(上游无这些字段名);
  `tools[].function.strict`(上游 tool schema 只有 name/description/parameters);
  `tool_choice`(上游**有**该 string 字段, 但 none/required/指定函数**全部不生效**, 行为与不传一致);
  `functions`/`function_call`(请求顶层旧形态)。
* 思考强度: `llm_utils_chat` 的 Go 结构体**没有**相关字段, 本实现不发送、下游传入一律忽略。
  官方档位走 Js→Rust IPC, 不是 HTTP。

### 响应映射

* 标准 SSE 分帧 `id:N\nevent:<name>\ndata:<json>\n\n`, 按空行切分, 无需第三方库。
* 响应侧扩展字段: `delta.reasoning_content`(CC 无标准位, 按业界通行命名透传)。
* 事件映射:
  * `metadata` → 首 chunk `id`/`created`/`model` 本地回填, `delta.role="assistant"`。
  * `timing_cost` → 丢弃(`provider_model_name` 是内部服务名, 不外泄)。
  * `output` → `delta.content`←`response`; `delta.reasoning_content`←`reasoning_content`;
    `delta.tool_calls`←`tool_calls`。
  * `extra_info` → 丢弃。
  * `token_usage` → 填 `usage`(见下)。
  * `done` → `finish_reason`(有 tool_calls 则改写, 见下), 随后 `data: [DONE]`。
  * `error` → 见「异常响应」, **必须先于内容帧判断**。
  * `progress_notice` → **裸字符串**(非 JSON), 丢弃; 解析须容忍非 JSON 帧。
* `output` 帧: `response` 与 `reasoning_content` **同帧互斥填充**, 都是**增量**(非累积快照)。
* `tool_calls` 按 `index` 累积: 首帧带 `index/id/type/function_call.name`, `arguments` 空串;
  后续帧 `id:"" type:"" name:""`, 只在同 `index` 补 `arguments` 片段。
* `multimodal_contents`/`phase` 实测恒 `null`。
* **必须改写**: 上游工具轮次 `finish_reason` 也只回 `stop`, 本实现在本轮产出 tool_calls 时
  改写为 `tool_calls`(符合 CC 规范)。不改写则依赖该字段的客户端会提前结束 agent 循环。
* 响应 `id`/`created` 由我方生成(上游无 id 与时间戳, 只有 `event:metadata` 的内部 `session_id`)。

### usage 映射

* 字段: `prompt_tokens`/`completion_tokens`/`total_tokens`/`reasoning_tokens`/
  `cache_read_input_tokens`/`cache_creation_input_tokens`/`*_total`/`cluster`。
* `cached_tokens` ← `cache_read_input_tokens`; `reasoning_tokens` ← `reasoning_tokens`。
* ⚠️ **`cache_read_input_tokens` 存在但恒为 `0`**(3 次连发 + 经网关多组前缀 + 换模型复测, 全回 0)。
  上游未真正做前缀缓存命中统计, 下游 `prompt_tokens_details.cached_tokens` 恒为 0。
  本实现仍按映射, 上游一旦填值即自动生效。
* `*_total` 系列全为 0(会话累计量, 本实现无会话态), `cluster` 丢弃。

## 令牌刷新

* 端点: `POST https://api.trae.cn/trae/api/v3/oauth/ExchangeToken`(无认证)。
  来源: 抓包
* body: `{ClientID, ClientSecret:"", RefreshToken, DeviceInfo{...}, DeviceProof{...}, IDEVersion:"3.4.42"}`。
* `DeviceProof` 签名: `["POST","/trae/api/v3/oauth/ExchangeToken",ClientID,RefreshToken,
  Timestamp,Nonce].join("\n")`, 用设备私钥 ECDSA-SHA256 → DER → 标准 base64。
  **注意 signing payload 是 RefreshToken 本身**, 不是 JSON body。
* 最小必填集实测为 `{ClientID, RefreshToken}` + 上述 DeviceProof 结构; `GrantType` 会导致 10101。
* ⚠️ **控制面是另一套信封**(与其余接口 `{"code":…}` 不同):
  `{"ResponseMetadata":{...,"Error":{"Code","Message",...}},"Result":{...},"success","logId"}`,
  错误解析须单独分支。`400 Code:"10101"`=参数无效, `401 Code:"20101"`=令牌无效。
* `Token` 过期时对话接口回 `401 {"code":1001}`。**我方策略**: `exp` 前主动续期, 401 兜底触发续期后重试一次。
  官方客户端不因 401 续期(按本地 `exp` 判断), 属我方设计。
* ⚠️ 旧 `RefreshToken` 在续期后是否作废**未验证**, 故实现按「无条件写回新值」处理。

## 余额获取

* 端点: `POST https://api.trae.cn/trae/api/v2/pay/ide_user_ent_usage`。Host `api.trae.cn`。
  来源: 抓包
* 请求体: `{"require_usage":true,"req_source":1}`。`req_source`: 桌面 `1`, web `3`。
* 头与签到相同(VSCode UA 那套, **不带** `x-machine-id`)。
* 响应: `{total_balance, balance_summary[{source,total_balance}], is_credits_billing,
  usage_summary{...}, user_entitlement_pack_list[], trial_status}`。对外取 `total_balance`。

## 签到

* Host `api.trae.cn`(签到/余额在此域, 登录在 `api.trae.com.cn`, **不要统一**)。
* 必需头: `user-agent: VSCode 1.107.1 (Trae CN)`、`authorization: Cloud-IDE-JWT <jwt>`、
  `x-app-version`、`x-device-id`、`x-device-type`、`x-os-version`。
* 端点:
  * `POST /trae/api/v2/ug/checkin_credits/status` body `{"req_source":1}`
  * `POST /trae/api/v2/ug/checkin_credits/claim` body `{"req_source":1}`
* ⚠️ **body 是裸 JSON, 没有 `{"data":…}` 外壳**。曾据 `sent_body_bytes` 误判为包了 data 外壳,
  后经 mitmproxy 抓明文证实是裸体(16 字节)。
* `req_source = ii(client) ? 2 : 1`, IDE 版为 `1`; 传 `3`(web) 与缺 `x-device-id` 都会回 `9004`。
* 抓到的完整头含 `x-helios`/`x-medusa`/`x-neptune`(三方 SDK 密钥材料), **本实现从不发, 也能签到成功**。
* ⚠️ **claim 语义陷阱**: 当日已签到时再调 `claim`, 仍返回 `200 {"code":0,"message":"success"}`,
  与领取成功无法区分。故不能靠返回值判成败, 只能: ① `status` 判 `enable && !checked_in` → ② `claim` → ③ 复读 `status`/`ide_user_ent_usage`。
  重复调用无副作用(不扣款、不重复发分)。`checked_in == true` 时直接跳过、不调 claim。
* 字段语义: `checked_in:true`=今日已签到(账号级); `did_checked_in:true`=**该设备**今日参与过(设备级)。
  实测 `did_checked_in` 由服务端按该设备真实签到记录写, 伪造 did 拿不到。
* **设备号 `9074` 归因(未定论)**: 换成「本机官方客户端在用的 did」后成功, 而工具随机生成的 16 位 did 回 9074。
  但机制未定(可能是 did 注册 / 参与记录 / 设备号维度限流)。**保留「用本机官方客户端 did」做法**(已被真实成功验证),
  不要再声称找到精确机制; `9074` 仍按瞬时拥挤退避重试。
* did 形状: 16 位十进制数字, **不要从形状反推来源**(曾据 `×1000` 推断是时间戳+序号, 不成立)。
* `BoundDeviceID`(base36) 与 did 不同源, 客户端从不解析该字段, 与签到无关。
* 设备注册(`device_register`)不能自己造 did: 需 550 字节二进制密文(加密+签名 protobuf), 手工明文 JSON 一律回 0。
  现实做法: 装了官方客户端就自动探测 did, 没装就在 `credential.toml` 手填 `checkin_device_id`。
* 本实现探测 did(全只读、纯本地): ① `storage.json` 的 `iCubeAuthInfo://icube-dc:<did>` 键名;
  ② `logs/aha_log/aha_electron_*.log` 的 `device_id: <did>`/`did: <did>` 打点。
  优先级: `checkin_device_id`(手工)→ 本机探测 → 登录上报的 `device_id`。
* ⚠️ **仅签到用这个设备号**: 对话/目录仍用 `device_id`, 因 `x-device-id` 与登录上报的 `DeviceInfo.DeviceID` 绑定。
* 重试与判定口径(对齐官方客户端 `main.js`):
  * `code=0` → 正常; `code=9074` → 退避重试(status 2 次 / claim 3 次, 2s/4s/8s);
    `code=1001`/`1002` → `Unauthorized` 触发续期/重登, **不重试**; 其它非 0 → 不重试。
  * 不论 claim 成功/失败/重试耗尽, **最后一步都复读 `status`**: 只要变成已签到就算成功。
  * `did_checked_in === true` 也算已签到, 一并判断, 避免重复调 claim。

## 异常响应

**两类, 第二类是 HTTP 200, 只看状态码会漏。**

### HTTP 层

* `401 {"code":1001}` → 无 authorization/伪造 JWT → `401` + `authentication_error`, 触发本地续期。
* `400 {"code":4001,"message":"...expr_path=<字段>..."}` → 缺版本头/缺 app_id/重复 Content-Type 头 →
  `400` + `invalid_request_error`, `expr_path` 写进 message。
* `400 {"code":4001,"message":"...cannot unmarshal <类型> into Go struct field..."}` → 类型写错 →
  同上。
* ⚠️ 若请求本应齐全却报 `expr_path=app_id`, 优先怀疑**重复 Content-Type 头**, 不是 body 缺字段。

### SSE 流内错误(HTTP 200)

* 上游业务/限流错误时照样回 HTTP 200 + SSE, 帧形如 `event:error` + `{"code":4011,"message":...,"extra":null}`,
  后跟 `event:done` + `{"finish_reason":"stop"}`。
* ⚠️ `done` 帧仍是 `finish_reason:"stop"`, **不能靠 `done` 判成败**, 必须拦截 `event:error`。
* code 含义: `4011` 限流(UA 不是 TTNet); `4001` 参数无效(假模型名/图片形态错/模型不在 function 目录内);
  `3003` 模型服务不可用(图片外链不可达等)。
* 下游策略(判定依据用「是否已产出内容帧」, **不用 error 的 id**):
  1. `error` 前无 `output` 帧 → 尚未发 200, 直接映射 HTTP 错误: `4011`→`429`+`rate_limit_error`;
     `4001`/`3003`→`400`+`invalid_request_error`; 未观测 code→`502`+`api_error`。
  2. `error` 出现在 `output` 之后 → 只能以 `data:{"error":{…}}` 结尾 + `[DONE]`。
  3. 重试: `4011` 与 `1001` 各重试一次, 间隔递增, 不做无限重试。
     - **实现位置**: `src/providers/trae/retry.rs`（策略）+ `mod.rs` 的 `chat`（接线）。
     - **可重试的判定依据**: 「是否已产出内容帧」——正文/思考/工具调用任一出现即**不重试**
       （内容已发给下游，重发会重复）；`usage` 帧不算内容。
     - `4011` → 退避后重发（间隔 2s 起，指数递增，上限 30s）。
     - `1001` / HTTP `401` → 续期后重发（`1001` 在 SSE 流内，`401` 在 HTTP 层）。
       续期用**双检锁**：并发请求同时收到 401 时只有一个真正续期，其余复用新令牌，
       避免重复轮换 refresh_token 互相作废。
     - 重试后仍失败 → 把上游错误原样交给下游（`4011`→429，`1001`→401）。
     - 网络层失败（连接断开等）**不重试**（重发也不会变好）。
  4. `3003` 的 message 只取首行, 丢弃后面 URL/Go 错误/Request id。

### 限流（4011）的实测特征

* ⚠️ **2026-12-23 定位**: 变体 A 的 4011 根本原因是请求体**缺 `usage` 字段或请求未加密**
  (旧协议)。补齐加密协议 + `usage` 后，同一账号同一凭证立即正常返回内容(实测)。
  即「限流」文案只是服务端对旧协议的拒答伪装，并非真的限流。
* 上游对账号的对话请求有**独立于余额的**频率/并发限制：实测配额余量 96% 时也持续回 `4011`。
* 认证已通过：有效凭证回 `4011`；无凭证/伪造凭证回 `1001`（HTTP 401）。故 `4011` 不是鉴权问题。
* 同一凭证下模型目录、余额、签到接口均正常，只有对话接口被拒。
* 触发后可在数小时内持续失败（窗口级限制），并非瞬时抖动——故重试只做一次，
  靠退避碰运气，**不能指望重试解决持续限流**。持续 4011 时应等上游窗口重置。
* 官方客户端对 `4011` 的行为未知（无同账号对照），但本项目按「限流」处理并映射成 429。

### `4011` / `4001` 的两种变体(2026-12-23 实测)

上游的 `4011` 有**两个 message 变体**，它们**不是**同一个故障：

| 变体 | HTTP | body | 含义 |
|---|---|---|---|
| A | 200 | `{"code":4011,"message":"We're sorry, your requests have exceeded the rate limit. Please wait and try again later."}` | 限流(流内 `event:error`) |
| B | 403 | `{"code":4011,"message":"access_rejected [U002]"}` | 准入拒绝(非流内，直接 HTTP 错误体) |

⚠️ 变体 B 的 HTTP 状态是 **403**，而 401/403 在 [`map_http_error`] 里都映射成 `Unauthorized`(→ 401)，
所以**变体 B 在下游看起来像“凭证失效”**，但它其实不是鉴权问题(同一凭证的目录/余额/签到都正常)。

* 变体 B 的成因: 上游准入网关对**单次请求**的判定，与账号配额无关。
  实测同一请求体、同一凭证，**密集连续 30 次全部成功**，隔 2~3s 发则约 20~30% 命中 403。
  ⇒ 更像「上游 LB 节点的准入策略不一致」或「请求去重/防重放」，
  **不是**本项目的请求构造 Bug。
* 与版本常量**无关**: 实测 `x-app-version` 取 `3.4.30` 与 `3.4.42` 成功率相同；
  `x-*-version-code` 取 `20261124` 与 `20261203` 也相同。故维护版本时不必担心引入此故障。
* 与 TLS/HTTP 版本**无关**: `reqwest`+rustls(HTTP/2) 与 `curl`+OpenSSL(HTTP/1.1、HTTP/2) 命中率相同。
* 上游 `4001`(`"the param is invalid"`) 同样是**间歇性**的：同一请求体连续发有时 200 有时 4001。
  ⇒ `4001` 也**不能**直接当成“参数写错了”，要结合重试结果判断。
* ⚠️ 因此 `4001` 目前**不在重试名单**里(见 §7.2 第 3 条)——若要补，
  须先确认「已产出内容后不重试」这条约束不被破坏。

### 不转发/放弃的上游能力

* 自主 agent 循环(`create_agent_task`)、服务端 PE 与行为开关、`access.identity_list` 准入、
  计费倍率等 CC 无法表达的项 → 放弃。
* 其余端点(`create_agent_task`、`workflow/*`、`get_resource_upload_url`、`batchInsert` 等)本实现不用。
