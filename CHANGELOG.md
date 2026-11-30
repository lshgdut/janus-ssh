## [0.4.1] - 2026-11-30

### 🚀 Features

- ✨ feat(tauri): scaffold Tauri 2 + React 18 rewrite
- *(schemas)* Profile domain (PortForward, Behavior, Profile)
- *(schemas)* Tunnel domain (TunnelState, Tunnel)
- *(schemas)* Host domain (SshHost, ResolvedHostConfig, ConnectionTestResult)
- *(schemas)* Settings domain (Theme PascalCase, AppSettings)
- *(schemas)* Barrel re-exports
- *(api)* Typed invoke wrappers for profiles
- *(api)* Typed invoke wrappers for tunnels
- *(api)* Typed invoke wrappers for ssh-config
- *(api)* Typed invoke wrappers for settings
- *(api)* Barrel re-exports
- *(utils)* Cn() tailwind class merger
- *(i18n)* Expand en + zh catalogs for refactored components
- *(query)* Central query key factory
- *(query)* Profile hooks (list + 4 mutations + toasts)
- *(query)* Tunnel hooks (list + start/stop/stopAll + toasts)
- *(query)* Ssh-config hooks (hosts, resolve, test)
- *(query)* Settings hooks (PATCH-shaped update + toast)
- *(query)* Barrel re-exports
- *(layout)* NavLink wrapper with active state
- *(layout)* Sidebar with localized nav
- *(layout)* ErrorBanner with i18n dismiss label
- *(feedback)* Toaster mount
- *(hooks)* UseThemeApplier (PascalCase theme)
- *(profiles)* EmptyState component
- *(profiles)* ProfileRow presentational component
- *(profiles)* ProfileListView consumes hooks
- *(hosts)* HostsView placeholder consuming useSshHosts
- *(settings)* SettingsView (theme PATCH + language switch)
- *(layout)* AppShell (sidebar + outlet + toaster + theme)
- *(router)* CreateBrowserRouter + tunnel-log placeholder
- *(ipc)* 帧协议、endpoint 文件与引擎所有权锁
- *(ipc)* IPC server 与 client
- *(cli)* CLI 骨架 —— 命令树、入口分流、输出层、目标定位
- *(cli)* Profile 子命令与转发规格解析
- *(cli)* Settings 与 host 子命令
- *(cli)* Tunnel 子命令、无头守护进程与 daemon 管理
- *(ui)* 引擎状态变更事件让 CLI 改动在 GUI 里立刻可见
- *(cli)* 加一条从 Swift 版迁移配置的命令
- *(gui)* 补上隧道状态、profile 编辑器和完整的设置页

### 🐛 Bug Fixes

- 🐛 fix(app): surface ProfileService errors from dual-write path
- 🐛 fix(ci): add pnpm-lock.yaml, fix TS implicit any, generate Cargo.lock on first run
- 🐛 fix(engine): resolve Rust compile errors blocking CI
- *(layout)* Make NavLink.icon optional, drop span wrapper
- *(test)* Polyfill window.matchMedia for jsdom 30 + useThemeApplier System branch
- *(verify)* Wire up `pnpm lint`, EOF newlines
- *(query)* Look up profile name in tunnel mutation toasts, restore {{name}} in i18n
- *(build)* 修复 Rust crate 的编译阻塞并让 CI 能跑测试
- *(persistence)* 用具名 ProfileEnvelope 取代坏掉的 flatten 信封
- *(persistence)* 消除 schema 版本的第二个真相源并清空构建告警
- *(engine)* 让 identifier 漂移可被测试发现并加固数据目录解析
- *(ipc)* 让帧的线上格式与 spec 一致并修复锁的跨平台判定
- *(ipc)* Endpoint 原子写入并补齐协议常量与版本校验
- *(ipc)* 消除帧写入的重复实现并修正跨平台与权限问题
- *(gui)* 移除失效的插件配置让 GUI 能真正启动
- *(cli)* 让错误类型带上 kind 并统一用 AppError
- *(cli)* 区分"引擎拒绝连接"与"引擎已消失"并加固所有权判定
- *(ipc)* 让连接失败与握手失败可区分，避免误删活引擎的登记
- *(cli)* 让 host test 区分不可达与未知 alias 并收敛重复的运行时适配
- *(ssh)* 让 ssh 配置的关键字与 host 模式匹配符合 ssh 语义
- *(ssh)* 让 ssh 进程的生命周期可被观察并真正终止
- *(cli)* 让守护进程记录日志并统一"是否在跑"的判定
- *(ssh)* 给自动重连加上真实的退避升级与上界，并堵住 stop 与重连的竞态
- *(ssh)* 用 Reconnecting 状态表示退避窗口，避免守护进程掐断自动重连
- *(ssh)* 让终态写入只落在真正没有 pending 重试的隧道上
- *(cli)* 用引擎状态判定隧道存活，并在启动失败时报错退出
- *(cli)* 不为被跳过的启动报成功，并让陈旧的隧道登记不再永久挡住启动
- *(ssh)* 不让注册表里的非正 pid 把调用者的进程组一起杀掉
- *(gui)* 让引擎冲突的提示在打包应用里也看得见，并收敛重复的引擎登记代码
- *(ssh)* 把孤儿清理拆成"删死条目"和"杀活孤儿"，并给启停加上 generation 守卫
- *(ssh)* 让 ssh 配置解析接受 keyword=value 并按 OpenSSH 规则处理注释
- *(gui)* 命令参数名按 Tauri 的 camelCase 约定
- *(gui)* 菜单栏图标换成带菜单的 template 图标
- *(ci)* Release workflow 不再把空的签名变量传给 Tauri

### 💼 Other

- Bump swift-actions/setup-swift from 2 to 3
- Trigger on feature branches + workflow_dispatch for verification
- Use npm install -g pnpm + Swatinem rust-cache
- Vitest + RTL test harness
- *(App)* Collapse 215-line monolith to RouterProvider
- *(features)* Use ErrorBanner in ProfileListView + HostsView for load failures
- *(hosts)* Revert HostsView to placeholder per spec (T7 out of scope)
- *(persistence)* 为 profiles.json 信封往返补上失败测试
- *(adr)* 修正 ADR-0013 关于编译器强制穷尽匹配的说法
- *(engine)* 为数据目录解析补上失败测试
- *(engine)* 抽出 engine::bootstrap 与 app_paths，让引擎脱离 Tauri
- *(commands)* 为 commands::api 补上失败测试
- *(commands)* 抽出传输无关的 commands::api 命令体
- *(ipc)* 为 endpoint 文件与帧协议补上失败测试
- *(ipc)* 为 IPC 端到端往返补上失败测试
- *(ipc)* 收尾 endpoint 写入清理与 tunnel_count 的措辞
- *(ipc)* 钉住拒绝原因映射并让分派覆盖测试不再假绿
- *(cli)* 为 CLI 骨架补上失败测试
- *(cli)* 为转发规格与 --set 解析补上失败测试
- *(cli)* 为 settings 与 host 子命令补上失败测试
- *(cli)* 去掉 Owner::call 这个没人用的 helper
- *(cli)* 让 host 配置测试不依赖开发机的 ssh 配置
- *(cli)* 为 tunnel/daemon 子命令补上失败测试
- *(cli)* 端到端覆盖 profile 的生命周期（含引擎链路）
- 更正磁盘格式兼容性的说法并归档已知问题
- 把已知问题里几处说得太满的地方收窄
- 更正 known-issues 与 CLAUDE.md 里与代码不符的说法
- *(cli)* 让"立刻死掉"的假 ssh 真的立刻死掉，消除测试的时序抖动
- 让架构文档与 ADR 反映 CLI 与 IPC 的真实结构
- *(cli)* 让 host list 的测试不再读开发者真实的 ssh 配置
- 把常用命令与发版流程接回 Makefile
- 重新生成 CHANGELOG.md
- 加一条 make install-app,把打包好的 App 装进 /Applications

### 🚜 Refactor

- 🔥 refactor!: abandon Swift stack, migrate to Tauri (v0.4.0)

### 📚 Documentation

- 📝 docs(adr): add ADRs 0011-0013 + update architecture.md

### ⚙️ Miscellaneous Tasks

- 🔖 chore(release): update CHANGELOG for 0.4.1
## [swift-v0.3.1-final] - 2026-09-09

### 🚀 Features

- ✨ feat(engine): add Profile.duplicated(takenNames:) with collision-aware naming
- ✨ feat(app): add AppContainer.duplicateProfile + in-flight draft tracking
- ✨ feat(ui): add Duplicate Profile… to ProfileCard menu

### 🐛 Bug Fixes

- 🐛 fix(ssh): plug 5 handle / pipe / observer leaks in SSH lifecycle
- 🐛 fix(app): break MenuBarExtra ↔ NSStatusItem binding CPU loop
- 🐛 fix(ci): pin Swift 6.0.3 via setup-swift on macos-14/15 runners

### 🎨 Styling

- 💄 style(ui): bump ProfileCard ··· menu button to 32x32 + .body

### ⚙️ Miscellaneous Tasks

- 🔖 chore(release): update CHANGELOG
- 🔖 chore(release): bump 源 Info.plist 0.3.0 → 0.3.1 + Makefile VERSION 默认
## [0.3.1] - 2026-09-02

### 🐛 Bug Fixes

- 🐛 fix(xcodeproj): embed JanusSSHTunnelEngine framework in Contents/Frameworks

### ⚙️ Miscellaneous Tasks

- 🔖 chore(release): update CHANGELOG
- 🔖 chore(release): bump 源 Info.plist 0.2.0 → 0.3.0 + Makefile VERSION 默认
## [0.3.0] - 2026-09-01

### 🐛 Bug Fixes

- *(changelog)* Revert 1e78044 (CHANGELOG 误清空 cliff 跑空 commit)
- 🔧 fix(changelog): cliff filter_unconventional=false + body 截断
- 🐛 fix(release): 修 --bump "$VERSION" 让 git-cliff 报 invalid value
- 🐛 fix(tunnel): drop stale .terminated events across restart
- 🐛 fix(makefile): rename DMG mount var from 'MN T' to 'DMG_MNT'

### 💼 Other

- Bump softprops/action-gh-release from 2 to 3

### 📚 Documentation

- 📝 docs(changelog): 恢复 CHANGELOG.md 到 cliff auto 跑空前的 0.2.0 段

### 🎨 Styling

- 🎨 style(profile-editor): spacious padding + save lock + label column
- 🎨 style(profile-list): fixed-column forwards list

### ⚙️ Miscellaneous Tasks

- 🔖 chore(release): update CHANGELOG for 0.3.0
- 🔖 chore(release): update CHANGELOG
- 🔖 chore(release): update CHANGELOG for v0.3.0
## [0.2.0] - 2026-08-26

### 🐛 Bug Fixes

- 🐛 fix(popover): AutoKeyPopover 子类 + show() 后立刻调度 makeKey
- 🐛 fix(popover): SwiftUI Button 换成 .onTapGesture + swallow 打开那下 click
- 🐛 fix(popover): 时间窗 swallow + Settings/Refresh 自动 dismiss
- 🐛 fix(popover): Open Application 触发后也 dismiss popover
- 🔥 fix(debug): 移除 menu-bar-debug.log 临时日志
- 🐛 fix(tunnel): Stop All 应立刻把所有 tunnel 置 .stopped,不再被 autoReconnect 误重连
- 🐛 fix(tunnel): userRequestedStop Set 泄漏 #4 — 多加两道防御
- 🐛 fix(release): VERSION 参数真正改 .app 的 Info.plist,About 面板跟文件名对齐

### 📚 Documentation

- 📝 docs(release): ad-hoc DMG 配 RELEASE-README + install-unquarantine.command

### 🎨 Styling

- 🎨 style(profile-card): 把状态 pill 从右侧挪到 title 旁
- 💄 style(status-badge): halo 周期 2.6s + RadialGradient 软边 + clip 行
- 💄 style(status-badge): halo 范围 1.2→2.4(上一版调太紧)
- 💄 style(status-badge): halo 中心透明度 0.7 → 0.45

### 🧪 Testing

- ✅ test(engine): 加 stopAll autoReconnect 回归 + 修测试 target Swift 6 编译错

### ⚙️ Miscellaneous Tasks

- 🔧 chore(debug): 加 menu-bar-debug.log 临时日志
- 🔧 chore(build): 加 Makefile 暴露 release / dmg / dmg-quick / build / test / clean
- 🔖 chore(release): bump 源 Info.plist 0.1.1 → 0.2.0 + CHANGELOG.md 0.2.0 段
## [0.1.1] - 2026-08-25

### 🚀 Features

- *(profile-card)* 新增 PrimaryButtonStyle,Start 按钮对齐设计图
- *(profile-card)* 新增 SecondaryButtonStyle,Stop 按钮对齐设计图
- *(profile-card)* Error pill 文案按 TunnelError 智能推断
- 🎨 feat(ui): Settings 危险区 + MenuBar 设计还原
- 🎨 feat(ui): 主题切换 + 编辑器/菜单栏 UX 全套优化

### 🐛 Bug Fixes

- *(profile-card)* Retry 按钮去掉红色 tint,对齐设计图蓝色
- 🐛 fix(profile-card): Start/Retry/Stop 按钮无响应
- 🐛 fix(popover): 修 MenuBar popover 按钮要点两下才生效

### 💼 Other

- .gitignore 加 .superpowers/(sdd 进度台账)
- Profile Editor 持续重写 + SSH Tunnel Engine 调整

### ⚙️ Miscellaneous Tasks

- 🔖 chore(release): cut 0.1.1
## [0.1.0] - 2026-08-21

### 🚀 Features

- Initial Janus SSH implementation (M1-M10)
- 设计 Janus SSH App 图标
- SSH Hosts 页面重写 — 紧凑专业版
- SSH Hosts 测试结果在按钮上显示
- Profile Editor 全面重写 — 对齐 OpenDesign 设计图

### 🐛 Bug Fixes

- Sidebar navigation state sharing between SidebarView and DetailView
- SSHConfigParser 支持 Include 递归 / glob / 循环保护
- 移除 LSUIElement,让 App 显示在 Dock 和 Cmd+Tab
- 配置 ASSETCATALOG_COMPILER_APPICON_NAME 让 AppIcon.icns 生成
- Menu Bar 配色 + 图标适配系统 light/dark
- Menu Bar 图标统一为 Janus 双弧设计(单色 template)
- Profile Editor Forward 行 — 数字输入框左对齐 + FieldCell
- SSH Config 多 alias 展开 + hostname 回退到 alias
- 修复 NSXPCDecoder 警告 — MenuBarExtra 改用 .menu 模式
- Profile Editor 改用独立 Window + 加回 ProfileCard

### 💼 Other

- Add Xcode project for JanusSSH macOS app
- Complete macOS App build + DMG (v0.1.0)
- Gitignore *.dmg and build/ artifacts
- Optimize .gitignore — dedupe entries, organize by category
- Gitignore .claude/settings.local.json
