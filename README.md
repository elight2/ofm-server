# ofm-server

## 简介
* [ofm插件](https://github.com/Ebony-Vinyl/dsh-our-free-model)的服务器重写版本, 部分逻辑参考其代码
* 聚合各AI厂商的免费额度, 转发为 OpenAI Chat Completions API, [上游供应商信息](./PROVIDERS.md)
* 自动签到: 定时检查签到, 领取每日积分
* 感谢以下网站提供信息: [赛博鸡蛋1](https://freeegg.top/), [赛博鸡蛋2](https://jidan.si/)

## 使用说明

### 快速上手
1. 下载[最新版本](https://github.com/elight2/ofm-server/releases/latest), 注意按照系统选择
2. 运行`ofm-server login 供应商id`登录需要使用的[供应商](./PROVIDERS.md), Windows端此部分需要使用cmd操作
2. 无参数启动程序, 进入服务模式
3. 在客户端里填写[API配置](#API配置)

### 完整命令行参数
* `ofm-server`或`ofm-server serve`: 启动服务
* `ofm-server login 供应商id`: 获取供应商的登录凭证并保存
* `ofm-server claim 供应商id(写all签到所有)`: 签到（每次签到写入 `运行目录/providers/供应商id/claim.log`，保留最近 50 条）
* `ofm-server status 供应商id(写all输出全部供应商的简要信息)`: 获取供应商当前信息(输出接入状态, 当前余额, 最近一次成功签到的时间与增量, 凭证到期时间, 模型列表)
* `ofm-server config`: 打印[默认配置文件](./config.example.toml)
* `ofm-server refresh 供应商id(写all刷新全部)`: 刷新供应商登录令牌
* `ofm-server clear log`: 清空所有log文件
* `ofm-server clear credential`: 清空所有credential文件(慎用, 需要全部重新登录!)
* `ofm-server help`: 命令帮助(-h --help也可)

### 客户端插件
* 用于把本项目集成到不同客户端
* 目录: `./extensions/`
* 部分客户端可以直接填写API配置, 不需要插件

### API配置
* 默认不检查API Key, 可以使用配置文件手动开启
* 地址: 默认`http://127.0.0.1:3060/v1`, 可以使用配置文件修改
* 转发出的模型名称: `供应商id/模型名`

### 配置文件
* 位置: `运行目录/config.toml`
* [默认配置](./config.example.toml)
* 详细功能看默认配置里的注释

### 其他
* 登录凭证存储目录: `运行目录/providers/供应商id/credential.toml`
* 签到记录: `运行目录/providers/供应商id/claim.log`
* 限速功能: 两次请求之间的最小间隔(默认2s), 下游客户端请求频率过高则等待, 防止风控, 可以使用配置文件修改
* Windows版本需要Microsoft Visual C++ 2015-2022 Redistributable([全家桶安装](https://github.com/abbodi1406/vcredist))

### 局限性
* 由于每个供应商接口差异大, 没有实现对上下文限制的获取和思考强度的修改
* 部分供应商没有获取缓存读取token数量功能, 无法在下游客户端显示缓存命中率
* 部分供应商有模型计费倍率信息实现, 但是为了避免模型名称变换, 没有向下游发送倍率信息

### 修正提示词
* 部分供应商的模型表现可能与官方模型不同, 工作效果变差, 可以添加自定义系统提示词修正模型行为: `运行目录/prompts/供应商id.md`会自动加入系统提示词发送给模型(如果放置同名空文件则视为不添加修正提示词), [每个供应商的默认版本](./default-prompts/)

#### 模型修正提示词测试
* 让官方模型和供应商提供的模型完成同一个项目, 对比其工作log, 得到模型变化, 从而写出修正提示词
* 测评项目: `./std-benchmark/`
* 只说一句: `完成本项目`

## 技术信息
* 使用Rust语言
* 日志可接入systemd, 独立运行时输出到终端

## 构建

### Linux
* release模式: `cargo build --release`
* 产物: `./target/release/ofm-server`

### Windows(Linux交叉编译)
* `cargo xwin build --release --target x86_64-pc-windows-msvc`
* 产物: `./target/x86_64-pc-windows-msvc/release/ofm-server.exe`
