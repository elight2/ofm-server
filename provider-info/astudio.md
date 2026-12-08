# AStudio 客户端协议（讯飞 AStudio / 星辰 AStudio）

> 只记录结论, 不记录分析过程。
> 每条结论标明来源: `<模块名/包名>` + `@ "<可搜索锚点>"`; 抓包/实测结论写 `来源: 抓包` / `来源: 实测`。

* 文档更新日期: 2026-12-08(解包 3.7.3 复核)
* 版本(安装包文件名里): `3.7.3`(Windows x64, 安装包 `AStudio-3.7.3-windows.exe`)
* 解包方式: 安装包是 **.NET 自定义安装器**(非 NSIS/Inno/7z 标准封装), `7z l` 只识别到外层 PE(`Name = AstronInstaller.dll`)。
  真正的应用载荷是一段内嵌 **7z 归档**(LZMA2, `Blocks = 551`), 从 PE 尾部起, 需按 7z 签名定位后裸解:
  1. 在文件里找 `7z` 魔数(字节 `37 7a bc af 27 1c`)首次出现处 → 3.7.3 为偏移 `11907966`(`0xB5B37E`), 3.7.1 为 `11907982`(`0xB5AE8E`);
     之后还有两处是 7z 结构内的假签名(在归档末尾), **只取第一处**。
  2. `dd if=AStudio-3.7.3-windows.exe of=payload.7z bs=1 skip=11907966`(或 python 切片), 用 `7z x payload.7z` 解出。
     根目录为 `locales/`、`resources/`。
  3. `resources/app.asar` 是 Electron asar(标准格式, 头部 `04 00 00 00` + 长度 + JSON 清单)。
     可直接用 Python 解析 asar 头(`json` 清单, 文件 `offset` 相对 `16 + 头部长度对齐`)取任意文件, 无需 `asar` 工具。
     也可先 `7z` 只解出 `resources/app.asar` 存盘, 再用脚本抽取。
  4. **代码全在 `apps/` 下的 JS 里**, 无需运行客户端。`app.asar.unpacked/` 只有二进制原生模块(可忽略)。
* 最新版客户端获取方式: 版本查询 `GET https://agent.xfyun.cn/xingchen-studio/client/releases/latest` → `data[]` 每项含 `platform`(`win`/`mac`)、`arch`、`version`、`downloadUrl`、`fileName`、`size`、`sha512`、`pubDate`(该端点**无需登录**); 当前 Windows x64 直链 `https://astudio-cdn.xf-yun.com/downloads/astroncode_package/AStudio-3.7.3-windows.exe`, macOS arm64 直链 `https://astudio-cdn.xf-yun.com/downloads/astroncode_package/AStudio-3.7.3-arm64.dmg`。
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
* 登录/认证域 = `authBaseUrl` = `https://agent.xfyun.cn/xingchen-studio/`(预发 `pre-agent.xfyun.cn/…`, 开发 `dev-agent.xfyun.cn/…`)。
    登录/鉴权/积分/会员/资料接口与 `auth/bearer-token` 都挂在这个域名下; 见「登录」。
    来源: `index.mjs` @ `"authBaseUrl: \"https://agent.xfyun.cn/xingchen-studio/\""`、@ `function resolveAstronRuntimeProfile`

<!-- 以下各段按 template 逐段补全 -->

## 登录

### 概览

- 三种登录, **全部走 cookie 会话**(最终都变成一组 cookie), 无 OAuth/PKCE(与 trae/codearts/minimax 不同)。
- 微信扫码(SSO `sso.xfyun.cn`) / 短信验证码 / 账号密码。扫码流程**不经过极验**; 短信与密码登录**都要过极验 geetest**。
- ⚠️ **可自动化性(关键)**: 短信/密码的极验是**前端解滑块**才能拿到 `geetest_validate`/`geetest_seccode`
  (`https://static.geetest.com/static/tools/gt.js` 的 `initGeetest`, `product: "bind"`, `verify()`→`getValidate()`), 命令行难复刻;
  **微信扫码登录不需要极验**, 最适合命令行/无头实现(**推荐**)。
  来源: `client/assets/main-DDDe2S0e.js` @ `https://static.geetest.com/static/tools/gt.js`、@ `window.initGeetest?.({...https:!0,offline:!t.success,product:\`bind\`...})`
- 登录成功后凭证 = `account_id` + `token` + (`ssoSessionId`) cookie; **模型调用令牌是另一把 JWT**(`modelBearerToken`,
  由 `POST auth/bearer-token` 换来), 不是登录 cookie。
- ⚠️ 客户端**自己起本地回环服务**(`apps/server`), 前端再调本地 `/api/astron-auth/*`; 这些本地端点只是把请求转发到上游。
  我方实现**直接打上游域名**, 不需要复刻本地回环层。

### 公共请求头(所有上游请求)

- 版本头: `clientType` = `21`(Windows)/`22`(macOS), `studioVersion` = `3.7.3`(纯数字版号, 去后缀)。
  来源: `index.mjs` @ `function resolveAstronStudioClientType`(`win32→"21"`,`darwin→"22"`)、@ `setAstronStudioClientIdentityHeaders`(`headers.set("clientType"…)`,`headers.set("studioVersion"…)`)
- 另一条: `clientVersion: 3.7.3`, 仅当目标域名属于 `xfyun.cn`/`xf-yun.com`/`iflytek.com`/`iflysec.com` 时注入。
  来源: `outbox-Bu_hCcWg.mjs` @ `function withClientVersionHeaders`、@ `isClientVersionDestination`
- 未带 cookie 时: 响应无 `{code,data}` 也会被当成功(如 `whoami` 回 HTTP 200), 判定登录态一律看 cookie 是否换来 `modelBearerToken`。

### 极验 geetest 风控(短信 / 密码登录前置)

- 配置端点: `GET {authBase}chat/gee-captcha`(免登录)。响应 `{flag:true,code:0,data:{gt,challenge,success,new_captcha}}`。
  来源: `index.mjs` @ `getGeetestConfig` @ `requestAuth("chat/gee-captcha"…)`; 实测确认响应形状(2026-12-02)。
- 极验是**前端滑块**: 动态加载 `https://static.geetest.com/static/tools/gt.js`, `initGeetest({gt,challenge,offline:!success,product:"bind"})`,
  过滑块后 `verify()` → `getValidate()` 得到 `geetest_challenge`/`geetest_validate`/`geetest_seccode`。`success=1` 表示免验证(可直接 verify)。
  来源: `client/assets/main-DDDe2S0e.js` @ `window.initGeetest?.({...https:!0,offline:!t.success,product:\`bind\`...})`、@ `e.getValidate()`
- ⚠️ `geetest_seccode` 提交前要做 **base64**: `Buffer.from(geetestSeccode).toString("base64")`。
  来源: `index.mjs` @ `function captchaFormData`(`formData.append("geetest_seccode", Buffer.from(captcha.geetestSeccode, "utf8").toString("base64"))`)
- ⚠️ 因此短信/密码登录**难在命令行自动化**(需解极验滑块); 微信扫码不经过极验。

### 短信登录(需极验滑块, 命令行难自动化)

- 发码: `POST {authBase}login/mobile/send-verify-code`, `multipart/form-data`:
  `mobile` + `countryCode=86` + 极验三件套(`geetest_challenge`/`geetest_validate`/`geetest_seccode`)。
  来源: `index.mjs` @ `sendSmsCode` @ `requestAuth("login/mobile/send-verify-code"…)`
- 登入: `POST {authBase}login/phone-quick-login`, `multipart/form-data`: `mobile` + `verifyCode` + `countryCode=86`(**不带极验**)。
  来源: `index.mjs` @ `loginWithSms` @ `requestAuth("login/phone-quick-login"…)`
- 响应(`{flag,code,data}` 会被 `unwrapEnvelope` 拆到 `data`)关键字段: `account_id` / `token`(或 `ssoSessionId`) /
  `uid`(可缺) / `mobile|phoneNum|phone` / `isNew` / `username|nickname` / `avatar`。
  来源: `index.mjs` @ `function completeLogin`(`token = login.token ?? login.ssoSessionId`,`!login.account_id || !token` 即失败)
- 手机号校验: 中国大陆 `^1[3-9]\d{9}$`; 验证码 `^\d{6}$`。来源: `MAINLAND_MOBILE_PATTERN`、`SMS_CODE_PATTERN`

### 密码登录(同样需极验)

- 端点: `POST {authBase}login/check-account`, `multipart/form-data`:
  `accountName` + `accountPwd` + 极验三件套(`geetest_challenge`/`geetest_validate`/`geetest_seccode`, seccode 需 base64)。
  来源: `index.mjs` @ `loginWithPassword` @ `requestAuth("login/check-account"…)`
- 响应与后续 `completeLogin` 流程同短信。密码账号名非纯数字(纯数字视为手机号, 不用作 nickname)。

### 微信扫码登录(无需极验, **推荐命令行实现**)

- 全部走 SSO 域 `https://sso.xfyun.cn/`(预发 `https://ssodev.xfyun.cn/`), 带 `X-Requested-With: XMLHttpRequest`。
  来源: `index.mjs` @ `const ASTRON_WECHAT_SSO_BASE_URL`、@ `function requestAstronWechatJson`
- 生码: `GET {sso}SSOService/wx/scanlogin/qrcode?fd=<8位>`; `fd` = 8 个取自 `ABCDEFGHJKMNPQRSTWXYZabcdefhijkmnprstwxyz2345678` 的字符。
  响应 `data` = 二维码图片 URL(必须是 `https://mp.weixin.qq.com/…`); 返回 `{fd, imageUrl, expiresInMs: 60000}`, 二维码 **60s** 过期。
  来源: `index.mjs` @ `createAstronWechatQrCode`、@ `ASTRON_WECHAT_FD_PATTERN`、@ `ASTRON_WECHAT_QR_EXPIRES_MS`
- 轮询: `GET {sso}SSOService/wx/scanlogin/uids?fd=<fd>`。`code:-1` → `pending`(未扫码);`code:0` 的 `data`:
  `headimgurl`(头像) + `infoList[]`(每项 `uid`/`ssoSessionId`/`username`/`ssoUrl`)。
  0 个账号 → `unbound`; 1 个 → 直接登录; >1 个 → `select-account`(带 `[{accountId,username}]`, 需选后重投 `accountId`)。
  来源: `index.mjs` @ `pollAstronWechatLogin`、@ `function parseAstronWechatScanData`(`status: pending/unbound/select-account/authenticated`)
- 扫码后直接拿 `account_id(uid)+ssoSessionId` 当 cookie 走 `completeLogin`(无需先换 token)。
- 终端实现(实测可行, 无需自研编解码): 二维码是 `mp.weixin.qq.com` 下的 **JPEG**(430×430, 含中心 logo); 用 `image` 解码 + `rqrr` 识别出 URL(ECC-H 容得下 logo), 再用 `qrcode` 以该 URL 重新编码渲染成终端半块字符(`Dense1x2`), 手机可直接扫; 仅需这三个现成库。
  来源: 实测
- 绑定(可选): `POST {sso}SSOService/wx/scanlogin/bind`,`x-www-form-urlencoded`: `fd`/`accountId`/`ssoSessionId`/`isNew`。
  来源: `index.mjs` @ `function bindAstronWechatSession`

### 登录后置流程(completeLogin, 三法共用)

1. 组装基础 session: `{accountId, uid, token, ssoSessionId?, isNew?}`。
2. `uid` 或手机号缺失 → `GET {authBase}userInfo`(带 cookie)取 `data.userInfo.uid` / `.mobile`(仅补缺, 不报错)。
   来源: `index.mjs` @ `const ASTRON_USER_INFO_PATH$1 = "/xingchen-studio/userInfo"`
3. **换模型 JWT**: `POST {authBase}auth/bearer-token`(带 cookie) → `data.modelBearerToken`。
   该串必须是 **HS256 JWT**(3 段 base64url, payload 含 `uid`/`iat`/`exp`), 否则判失败。
   来源: `index.mjs` @ `fetchModelBearerToken`、@ `function isAstronModelBearerJwt`
4. 迁移(可忽略): `POST {astronCodeApiUrl}/billing-migration/api/migration/start`, 头 `Authorization: Bearer <modelBearerToken>`+`Idempotency-Key: <uuid>`,
   body `{user_id: uid}`; 幂等、尽力而为 5 次。
   来源: `index.mjs` @ `migrateModelCredential`
5. 初始化租户应用: `POST {authBase}tenant-app/v2/init-app`(带 cookie) → `data.banned`(封禁标记)。
   来源: `index.mjs` @ `initializeTenantApp`
6. 持久化: 写 `astron-session.json` + 把 `modelBearerToken`/`uid` 投到 `~/.<acode>/config.toml` 的 `[model_providers.astron-spark]` 段
   (`experimental_bearer_token`/`uid`)。我方实现只需落盘 session 与 modelBearerToken。
   来源: `index.mjs` @ `persistAstronAuthState`、@ `updateAcodeToken`、@ `TOKEN_KEY = "experimental_bearer_token"`

### Cookie 形状(模型/账号接口都用)

- `Cookie: ssoSessionId=<sso>; sso_sessionid=<sso>; account_id=<accountId>; token=<token>`(sso 两写法都发, 有 ssoSessionId 才带)。
  来源: `index.mjs` @ `function cookieHeader`、@ `function buildAstronCookieHeader$1`
- 登入响应的 `token` 即 cookie 里的 `token`; 微信登录另带 `ssoSessionId`。

### 响应信封

- 普通接口统一 `{flag, code, desc, count, data, traceId}`; 客户端 `unwrapEnvelope` 判成功**只看 `code===0`**(不校验 `flag`), 取 `data`(无则整体), 失败文案取 `desc`/`message`/`msg`/`error`。
  来源: `index.mjs` @ `function unwrapEnvelope`、@ `function messageFrom`
- 注意: `fetchModelBearerToken` 另单独校验 `payload.flag===true`, 比 `unwrapEnvelope` 更严。来源: `index.mjs` @ `fetchModelBearerToken`
- 会话失效判定: HTTP `401/403` 或 `code∈{1002,1005}` 或 `code===80000`。来源: `isAstronSessionInvalidError`、来源: 实测

### 本地回环端点(复刻参考, 我方不实现)

- `GET /api/astron-auth/geetest-config` → geetest 配置; `POST /api/astron-auth/send-sms-code` body `{mobile, captcha:{geetestChallenge,geetestValidate,geetestSeccode}}`;
  `POST /api/astron-auth/login/sms` body `{mobile, verifyCode, wechatBindFd?}`; `POST /api/astron-auth/login/password` body `{accountName, accountPwd, captcha}`;
  `POST /api/astron-auth/qr-code` → `{fd,imageUrl,expiresInMs}`; `POST /api/astron-auth/qr-poll` body `{fd, selectedAccountId?}`。
  来源: `index.mjs` @ `astronAuthEffectRouteLayer` @ `"/api/astron-auth/send-sms-code"`、`"/api/astron-auth/login/sms"` 等
- `GET /api/astron-auth/session?mode=local` → `{session}`; login 成功回 `{session: publicAstronSession}`。
  `publicAstronSession` 字段: `accountId/uid/nickname/avatar/mobile/avatarColor/loginMethod/loggedInAt/ssoSessionId?/accessState/banned/wechatBindingPending?`。
  来源: `index.mjs` @ `function publicAstronSession`

## 模型列表

- `GET {astronCodeApiUrl}/api/v1/model-manager/models`, `Authorization: Bearer <modelBearerToken>`。来源: 实测
- **主机是 `astronstudio-api-volces-prod.xf-yun.com`**, 不是 `agent.xfyun.cn`(后者即使用 cookie 也 404/登录异常)。来源: 实测
- 响应 `{code:0,message:"success",data:{models:[...]}}`, 取 `data.models[].slug` 作对外模型名, `display_name` 仅展示。来源: 实测
- 只保留 `supported_in_api==true` 且 `visibility=="list"` 的模型。来源: 实测
- 上游无计费倍率字段, `rate` 恒空。来源: 实测
- 9 个模型(2026-12-02 实测): `xopglm52`/`astronclaw-auto`/`xopdsv4flash0731in`/`xopdeepseekv4pro0813`/`spark-x2.6`/`spark-x2.6-4b`/`zhipu/glm-5.3`/`zhipu/glm-5.3-flash`/`xdeepseek-flash-in`; 仅 `xdeepseek-flash-in` 支持图片(`input_modalities` 含 `image`)。(易变: 随账号权限变化) 来源: 实测

## 对话

- 只用 OpenAI **Responses API**: `POST {astronCodeApiUrl}/model-gateway/v1/responses`, `Authorization: Bearer <modelBearerToken>`。来源: 实测
- `/model-gateway/v1/chat/completions` 一律 404 `API endpoint not found`; 必须走 `/responses`。来源: 实测
- 请求 `{model, input:[...], stream, tools?, tool_choice?}`; `input` 项 `user`/`assistant`/`system` 用 `{role, content}`, `content` 可为字符串或数组。来源: 实测
- 内容数组: 文本 `{type:"input_text",text}`, 图片 `{type:"input_image",image_url:"data:..."}`。来源: 实测
- 工具定义比 chat 少一层 `function`: `{type:"function", name, description, parameters}`。来源: 实测
- `tool_choice` 支持 `"auto"`/`"none"`/`"required"`/`{type:"function",name}`, 均实测生效。来源: 实测
- 历史里的助手工具调用回传为顶层项 `{type:"function_call", call_id, name, arguments}`; 工具结果 `{type:"function_call_output", call_id, output}`。来源: 实测
- 流式每帧带 `event:` 名, `data` 为事件对象(SSE)。来源: 抓包
- 正文增量 `response.output_text.delta {delta}`; 思考摘要增量 `response.reasoning_summary_text.delta {delta}`。来源: 抓包
- 工具调用: `response.output_item.added {item:{type:"function_call",call_id,name}, output_index}` + `response.function_call_arguments.delta {delta, output_index}`。来源: 抓包
- `output_index` 是输出项位置(前面可能有 reasoning 项), 下游 `tool_calls[].index` 须从 0 连续编号, 故需重映射。来源: 实测
- 结束 `response.completed {response:{usage:{input_tokens,output_tokens,total_tokens,input_tokens_details.cached_tokens,output_tokens_details.reasoning_tokens}}}`。来源: 抓包
- 未正常结束 `response.incomplete {response.incomplete_details.reason}`(如 `max_output_tokens`→length)。来源: 实测
- 错误 `{"error":{code,message,type}}`: `invalid_prompt`→参数错误, `model_not_found`→模型不可用, `rate_limit_exceeded`→限流。来源: 实测
- 各模型默认推理强度 `high`(`default_reasoning_level`), 不传 `reasoning` 即默认且仍出思考摘要。来源: 实测
- 实测(2026-12-02): 非流式/流式/工具调用/工具结果回传/图片(仅 vision 模型)均正常。来源: 实测

## 令牌刷新

- `POST {authBaseUrl}auth/bearer-token`(Cookie 鉴权, 无 body) → `data.modelBearerToken`(HS256 JWT)。来源: 实测
- 刷新无需重新扫码, 只要登录 Cookie(`ssoSessionId`/`token`)仍有效; 返回新 JWT 覆盖旧的。来源: 实测
- JWT `exp` 即到期时间(秒); 当前令牌 exp 约 3 年后(`1890881854`)。(易变) 来源: 实测
- 失败(`flag=false`/`code≠0`/`80000`) → 登录态失效, 需重新登录。来源: 实测

## 余额获取

- `GET {authBaseUrl}points/balance`(Cookie 鉴权)。来源: 实测
- 响应 `data`: `{totalAmount,totalBalance,memberTotal/Balance,buyTotal/Balance,activityTotal/Balance,spark...,activityNextExpireTime}`; 对外主数字取 `totalBalance`。来源: 实测
- 实测(2026-12-02): `totalAmount` 随签到递增, 首次测得 `1800`/`totalBalance=493`(签到+100 后 `1900`/`582`)。来源: 实测

## 签到

- 签到 = **限时每日福利**(`DAILY_REWARD_DIALOG`), 无独立「领取」接口; 每日积分在服务端登录后发放, 前端点「领取」只是确认(`complete`)时才真正入账。来源: 实测
- `GET {authBaseUrl}client-popups/pending`(Cookie) → `data` 为弹窗数组; 每日福利项 `componentType=="DAILY_REWARD_DIALOG"`、`popupCode=="DAILY_LOGIN_REWARD_V1"`、`instanceKey` 为当天日期(如 `20261202`)、`payload:{title,content,confirmText}`。来源: 实测
- `POST {authBaseUrl}client-popups/complete` body `{popupId, instanceKey}` → `code:0`; 调用后当天积分入账(实测余额 482→582)、`pending` 返回空数组。来源: 实测
- 同一 `instanceKey` 重复 complete 幂等(不再加钱), 次日换新 `instanceKey`。来源: 实测
- 每日积分数由计划决定: `GET {authBaseUrl}membership/me` 取 `planCode`, `GET {authBaseUrl}membership/plan-config` 取 `plans[].dailyLoginPoints`(如 TRIAL=100/BASIC=200/PRO·ENJOY=400); `dailyLoginEnabled` 开关每日福利。来源: 实测
- 故 `claim` 流程: `pending` 找每日福利项 → 无则跳过(今日已签) → 有则 `complete` 确认入账 → 回读 `points/balance` 对账。来源: 实测
- 另有兑换码 `POST {authBaseUrl}redeem-codes/redeem` body `{code}`(非签到)。来源: `index.mjs` @ `redeemAstronCode`

## 异常响应

- 账号网关信封 `{flag,code,desc,data}`; 登录异常为 `code=80000` "登录异常，请重新登录"。来源: 实测
- 模型网关错误为 `{"error":{code,message,type}}` 或 `{code,flag,desc}` 信封。来源: 实测
- HTTP `401/403` 或 `code=80000` → 凭证失效。来源: 实测
