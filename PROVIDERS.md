# 供应商信息

## 基本信息
|编号|名称|id|厂家|官网|特殊情况|
|-|-|-|-|-|-|
|1|TRAE|trae|字节|www.trae.cn|kimi pro模型和qwen4max是会员专属, 不能用; 模型严重依赖修复提示词, 否则工作效果很差|
|2|商汤小浣熊|raccoon|商汤|xiaohuanxiong.com|限流严重|
|3|华为云 CodeArts Agent|codearts|华为云|codearts.huaweicloud.com|部分模型是"限时体验", 不一定长期可用|
|4|MiniMax Code|minimax|MiniMax|agent.minimax.cn|MiniMax-M2.7不可用|
|5|Loomy|loomy|讯飞|loomy.xunfei.cn|限流稍严重|
|6|WorkBuddy中国版|workbuddy|腾讯|www.workbuddy.cn|小心风控|

## 功能信息
* 具备的功能写`x`, 不具备的写空` `
* 图片功能标x的供应商不一定所有模型都支持图片

|编号|id|图片识别|工具调用|倍率信息|缓存读取信息|签到|令牌刷新|
|-|-|-|-|-|-|-|-|
|1|trae|x|x|x| |x|x|
|2|raccoon|x|x|x|x|x| |
|3|codearts|x|x|x|x|x|x|
|4|minimax|x|x| |x|x|x|
|5|loomy|x|x| |x|x| |
|6|workbuddy|x|x|x|x|x|x|

备注:
* 缓存读取信息: 指上游 `usage` 是否回缓存命中 token 并能透传给下游
  (`prompt_tokens_details.cached_tokens`)。
  - trae: `token_usage` 带 `cache_read_input_tokens` 字段, 但实测**恒为 `0`**
    (3.7k / 9.3k / 40k 前缀各连发两次, `deepseek-v4.1-flash` 与
    `DeepSeek-V4-Pro-Official` 全部回 0), 上游未真正上报命中, 故留空;
    代码已把该字段映射到 `cached_tokens`(`providers/trae/stream.rs`), 字段若被上游填值即可自动生效。
  - loomy: 协议文档早先记录的 usage 样例里没有缓存字段, 但实测连发两次同前缀第二次回
    `cached_tokens: 3328`(直连上游 11924 token 前缀回 11776), 上游确实会下发, 已由通用
    `core::chunk::parse_usage` 透传。
  - raccoon: 上游在 `prompt_tokens_details.cached_tokens` 回值(3.3k 前缀第二次命中 3328)。
  - minimax: `cache_read_input_tokens` 与 `input_tokens` **并列**, 本实现相加为
    `prompt_tokens` 并单列 `cached_tokens`(见 `providers/minimax/stream.rs` 注释)。
  - codearts: `prompt_cache_hit_tokens` / `prompt_tokens_details.cached_tokens`, 请求侧发
    `prompt_cache_key`; 前缀需 ≥约 2560 token 才可能命中。
  - workbuddy: `prompt_cache_hit_tokens` / `prompt_tokens_details.cached_tokens`。
