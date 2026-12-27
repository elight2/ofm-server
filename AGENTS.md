# 禁止行为
* 禁止修改的文件: `./AGENTS.md`, `./README.md`, `./config.example.toml`, `./PROVIDERS.md`, `./TODO.md`
* 需要的工具未安装时，须暂停工作要求用户安装，禁止绕路或自行安装
* 未经允许, **禁止修改项目目录外文件**

# 资料文件
* 工作时, 临时目录使用`/tmp/ofm-server/`, **禁止使用/tmp下其他位置**, **并且在工作结束后清空**, **如果工作未完成则不清空**
* openai api完整文档: `~/tools/docs/openai-openapi/`
* `./testdata/`: 本项目的测试目录, 测试前从`~/services/ofm-server`复制测试凭证, **禁止对复制来的凭证进行refresh测试**, **完成工作后清空测试目录**
* `./provider-info/`: 供应商的客户端分析及编写模板

# 工作记录
* 修改好一个功能后git提交文件，标明`[Committed by Agent]`，按照标准git commit格式写提交说明

# 代码要求
* 实现某个功能前, 先搜索可用的开源库, 避免重复造轮子
* 尽可能使用rust原生库
* 代码需跨平台(Linux/Windows)
* 及时清除不再需要的死代码
* 修改代码后及时修改注释, 保证正确

# 其他要求
* 功能细节不确定时询问用户，禁止猜测
* 启停ofm-server进程时检查pid, **禁止影响系统中原本运行的ofm-server**, 禁止应用最新更改到原本运行的服务, **禁止通过进程名执行kill**
* 测试时使用配置文件**关闭自动refresh功能**

# 测试

* 修改代码后, 必须进行构建测试
* 添加新的供应商实现后, 必须进行功能测试(仅需测试Linux版本)
* 涉及refresh令牌的测试, refresh成功后必须使用新令牌覆盖旧令牌保存, 防止丢失测试凭证
* **被测程序的运行目录必须是./testdata/, 禁止在项目根目录运行**

## 构建测试

### Linux
* 执行`cargo fmt && cargo clippy --all-targets -- -D warnings && cargo build --release`
* 在`testdata`中程序正常启动

### Windows
* 按照[readme](./README.md)里写的Windows编译命令构建
* 使用用户的默认wine prefix尝试启动Windows版程序, 启动成功即可

## 功能测试
* 按照[维护标准](./AGENT_MAINTAIN.md)对供应商的其中一个模型进行基本测试
