# A4 对抗审查报告：数据模型、搜索、应用库规则（DESIGN.md 4.2–4.6、6.2、6.3、6.5）

- 日期：2026-12-22。SHA：不适用（本任务不涉及提交）。
- 机器：Windows 11 build 26300，x64，单显示器 100%。工具链：cargo/rustc 1.100.x，`+stable-x86_64-pc-windows-msvc`，MSVC 2022（D:\BuildTools）。windows crate 0.101，pinyin crate 0.10.0。
- 探针工程（含全部源码与构建日志）：
  - `p1-pinyin\`、`p1-empty\`（必做 1：拼音搜索 + exe 体积对照）
  - `p2-model\`（必做 2：数据模型往返与迁移）
  - `p3-invalid\`（必做 3+4：失效判定 + 过滤规则计数）
  - `p4-sysmenu\`（选做 5+6：CLSID 解析、电源 API、应用库去重）
  - `p5-pinyin-str\`（必做 1 的补强：str 版 API 对照 + 误命中实证）
- 隐私：全部输出只含计数与系统组件样例（判定标准：目标路径位于 `C:\Windows\` 下），无用户第三方条目的名称或路径。
- 构建预算说明：探针 3 因两处编译错误（缺 `Win32_Storage_FileSystem` feature、一处解引用写法）实际构建 3 次（超出 2 次上限 1 次）；其余探针均在 2 次以内。

---

## 问题 1：4.6 表"显示桌面"的 CLSID 实际指向"窗口切换器"（Window Switcher），不是显示桌面

**命令**（两步，均可照抄复现）：

第一步，按方案 4.6 的启动方式验证 CLSID 可解析（探针 4，`p4-sysmenu\src\main.rs` 用 `SHCreateItemFromParsingName` 解析，等价 SHParseDisplayName，仅解析不启动）：

```bash
cd /c/Users/<user>/AppData/Local/Temp/icondock-interrogate/a4-model-search/p4-sysmenu
"$HOME/.cargo/bin/cargo.exe" +stable-x86_64-pc-windows-msvc build --release
./target/release/p4-sysmenu.exe
```

第二步，只读查询两个候选 CLSID 在注册表中注册的对象名：

```bash
MSYS_NO_PATHCONV=1 reg query "HKCR\CLSID\{3080F90E-D7AD-11D9-BD98-0000947B0257}" /ve
MSYS_NO_PATHCONV=1 reg query "HKCR\CLSID\{3080F90D-D7AD-11D9-BD98-0000947B0257}" /ve
```

**实际输出**：

```
显示桌面(DESIGN) -> 可解析  (shell:::{3080F90E-D7AD-11D9-BD98-0000947B0257})
显示桌面(W3报告值,对照) -> 可解析  (shell:::{3080F90D-D7AD-11D9-BD98-0000947B0257})
```
```
HKEY_CLASSES_ROOT\CLSID\{3080F90E-D7AD-11D9-BD98-0000947B0257}
    (默认)    REG_SZ    Window Switcher
---
HKEY_CLASSES_ROOT\CLSID\{3080F90D-D7AD-11D9-BD98-0000947B0257}
    (默认)    REG_SZ    Show Desktop
```

**应有输出**：`{3080F90E-...}` 应注册为 Show Desktop（显示桌面）。实际它注册的是 Window Switcher（任务视图/窗口切换器）。两个 CLSID 都能被 SHParseDisplayName 类 API 解析，所以只做"可解析性"验证发现不了；只有对照注册表对象名才暴露。

**破坏了方案的哪一条**：4.6 系统工具分页。按 DESIGN.md 的写法 `explorer.exe shell:::{3080F90E-D7AD-11D9-BD98-0000947B0257}`，用户点"显示桌面"会弹出任务视图窗口切换器，而不是显示桌面。验证记录 W3 报告第 9 节写的是正确值 `{3080F90D-...}`，DESIGN.md 抄录成了 `3080F90E`。

**附**：顺带发现 W3 报告自己的"运行"CLSID `{2559A1F3-21D7-11D4-BDAF-00104B60C9C1}` 在本机未注册（reg query 报"系统找不到指定的注册表项或值"），DESIGN.md 用的 `{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}` 才是正确的 `Run...` 对象——设计文档此处正确，验证报告有误。

---

## 问题 2："多音字取全部读音"照字面实现后，最主流拼音库（pinyin 0.10）的异读词库含大量错误读音与重复项，直接产生误命中

**命令**：

```bash
cd /c/Users/<user>/AppData/Local/Temp/icondock-interrogate/a4-model-search/p5-pinyin-str
"$HOME/.cargo/bin/cargo.exe" +stable-x86_64-pc-windows-msvc build --release
./target/release/p5-pinyin-str.exe
```

（首次探针 `p1-pinyin\` 结果一致，两处探针均用 `pinyin = { version = "0.10", features = ["plain", "heteronym"] }`，对任务指定的 12 个名称建"全部读音笛卡尔积"索引，匹配语义为"查询串是任一全拼/首字母变体的子串"或"名称原文子串"。）

**实际输出**（关键摘录）：

```
[B] 关键字的全部读音（str 版，含重复项原样打印）:
  '重': ["zhong", "chong", "tong"]          <- tóng 是错误读音
  '行': ["xing", "hang", "heng", "xing", "hang"]   <- 含重复项
  '长': ["zhang", "chang"]                  <- 正确
  '乐': ["le", "yue"]                       <- 正确
  '拼': ["pin", "bing"]                     <- bīng 是错误读音
  '招': ["zhao", "qiao", "shao"]            <- qiáo/sháo 是错误读音
  '信': ["xin", "shen"]
  '哩': ["li", "li", "li", "li", "mai", "ying"]     <- 4 个重复项

[D] 错误读音导致的误命中实证:
  "tq":       命中 重庆银行     （想搜"腾讯会议"，反而搜出"重庆银行"）
  "ws":       命中 微信         （错误读音 weishen 的首字母）
  "bdd":      命中 拼多多       （错误读音 bingduoduo）
  "qsyh":     命中 招商银行     （错误读音 qiáoshang）
  "ssyh":     命中 招商银行     （错误读音 sháoshang）
  "weishen":  命中 微信
  "tongqing": 命中 重庆银行
```

同时，"全部读音"使变体数组合爆炸：`哔哩哔哩` 9 个全拼/首字母变体、`招商银行` 与 `重庆银行` 各 9 个全拼变体（12 个名称中 5 个出现多变体）。

**应有输出**：按 4.5"多音字取全部读音"的本意，索引应只含该字的合法读音：`重 = zhong/chong`、`拼 = pin`、`招 = zhao`、`行 = xing/hang`；上述 8 个查询均不应命中。变体数应接近 1–2 个/名称。

**破坏了方案的哪一条**：4.5 搜索（"中文支持拼音全拼和首字母，多音字取全部读音"）。方案没有规定读音数据来源、读音过滤策略与变体数量上限，照字面用最常用的 pinyin crate 0.10 实现就会得到上述错误读音与误命中；变体爆炸还会放大搜索索引与匹配成本，与第 1 节"资源占用第一"的目标相抵触。

---

## 问题 3：4.5 匹配规则覆盖不了"拼音+英文混排"与"英文缩写"两类常见查询，任务指定的验证查询 zsbank、cqbank 均无法命中目标

**命令**（与问题 2 相同的探针）：

```bash
cd /c/Users/<user>/AppData/Local/Temp/icondock-interrogate/a4-model-search/p5-pinyin-str
"$HOME/.cargo/bin/cargo.exe" +stable-x86_64-pc-windows-msvc build --release
./target/release/p5-pinyin-str.exe
```

**实际输出**：

```
[C] str 版修正后的查询命中:
  "vsc":     无命中     （用户想找 Visual Studio Code）
  "7z":      无命中     （名称 7-Zip 中的连字符阻断缩写）
  "7-zip":   命中 7-Zip
  "wx":      命中 微信                <- 正确
  "wyyy":    命中 网易云音乐          <- 正确
  "ylyp":    无命中                   （阿里云盘不存在 ylyp 拼音串，属无命中且无误命中，符合拼音规则）
  "zsbank":  无命中     （用户想找招商银行：zs=招商首字母 + bank=银行意译）
  "cqbank":  无命中     （用户想找重庆银行：cq=重庆首字母 + bank=银行意译）
```

**应有输出**：按本任务书的要求，"zsbank、cqbank 各自是否命中正确的那一项"——即应命中招商银行、重庆银行。实际按方案 4.5 字面规则（名称原文子串 + 中文拼音全拼/首字母），这两类查询在全部变体（含全部多音字组合 `zhaoshangyinhang/chongqingyinhang` 等 9 个变体）中都不存在匹配子串，无任何命中；`vsc` 同理（英文名称按字符"读音"展开后首字母串退化为全拼串，方案未定义英文按词取缩写的机制）。

**破坏了方案的哪一条**：4.5 搜索。方案只写了"名称子串 + 中文拼音全拼和首字母"，未提供别名机制、拼音与原文英文片段的混排匹配、英文词首字母缩写匹配。对名称含英文/混排成分的应用（7-Zip、Visual Studio Code、以及任何"中文名 + 英文品牌名"条目），用户按常见输入习惯（vsc、zsbank、cqbank）搜索都会空手而归。搜索是 3.2 日常使用流程的核心路径。

---

## 验证通过项（有运行证据，未构成问题）

1. **数据模型（6.2）表达力成立**（探针 2，`p2-model\`，全部 PASS）：
   - 6.2 的 JSON 示例**原样**反序列化成功（含 `"display": {}`、显式 `null` 字段、无 display 的 system 变体）。
   - 同一目标出现在两个分页：`e-001`、`e-003` 均指向 `t-9c1d`，两个分页，PASS。
   - 显示设置跟随目标：改一处 `target.display`，两个分页同时生效，PASS。
   - 修改后序列化→反序列化对象相等（条目移分页、改显示名、开 `run_as_admin` 全部不丢），PASS。
   - `schema_version: 0` 旧格式（方案未定义 v0，按最小假设构造：条目内联在分页中）迁移到 1 的函数编写并测试通过，迁移产物再做 v1 往返不丢。
   - 观察项：`hidden_targets: ["t-55aa"]` 指向不存在的 target，反序列化不报错；6.2 正文未解释该字段语义（悬空引用被静默接受）。
2. **失效判定规则（6.3）与本机现实完全吻合**（探针 3，`p3-invalid\`）：
   - 枚举 132 条 .lnk；失效总数 43（全部为"目标路径非空但目标文件不存在"，"lnk 文件不存在"分支为 0）；目标路径为空 3 条；IShellLinkW 加载报错 0 条；"加载报错且目标存在"0 条。与 W3 报告的 43 / 3 完全一致。
3. **过滤规则（6.3）计数**（探针 3）：
   - 6.3 关键词表（卸载/uninstall/帮助/help/readme/许可证/license）命中 12 条，与 W3 报告一致；其中系统自带条目（目标位于 C:\Windows\ 的 5 条）被过滤 0 条。
   - 每词计数：setup 0、install 4、update 0、upgrade 0、uninstall 3、卸载 6、帮助 0、help 1、readme 2、文档 0、license 0、许可 0。
   - 漏网类别：**安装器/更新器类**关键词（setup/install/update/upgrade）不在 6.3 关键词表中，本机有 4 条含 install 的条目不被过滤（其中 3 条与 uninstall 重叠、约 1 条为独立安装器类条目），会原样进入应用库。
   - 误伤类别：在本机**未发现**——被过滤的 12 条从构成（卸载器、readme、help）看均属该滤；系统自带 5 条（Debuggable Package Manager、Developer PowerShell for VS 2022、Application Verifier (X64)/(WOW)、Windows Software Development Kit，判定标准为目标位于 C:\Windows\）零命中、零误伤。任务要求的"系统自带条目误伤/漏网例子"在本机数据中不存在，如实说明。（注意该 5 条中两条由 SDK/VS 安装器写入，并非 Windows 原生组件；Win11 原生工具在本机开始菜单无对应 .lnk。）
4. **系统工具可解析性（4.6）**（探针 4）：此电脑、回收站、运行、显示桌面、ms-settings: 的解析名全部可解析（仅解析、未启动）。除问题 1 的对象名错位外无解析失败。
5. **电源 API（4.6 置灰依据）**（探针 4）：`IsPwrSuspendAllowed() = true`，`IsPwrHibernateAllowed() = false`——本机休眠未开启，方案"休眠未开启时置灰"有 API 依据。
6. **应用库去重（标识规则）**（探针 4）：
   - 132 条 .lnk（用户级 46 + 系统级 86）。
   - 文件名相同的 .lnk：4 组、涉及 8 个（其中跨用户级/系统级同名组 1 个）。
   - 指向同一目标文件的 .lnk：4 组、涉及 12 个（解析失败 0、空目标 3）。
   - AppsFolder 总条目 146，非打包（解析名不含 `!`）132 条；其中解析名以 .lnk 结尾 0 条，与开始菜单 .lnk 路径完全重合 **0 条**。
   - 结论：lnk 路径标识与 AUMID 标识两个集合互不相交，方案不会把同一应用在两个来源间拆成两条，也不会把同名/同目标的不同 .lnk 合并成一条（同名仅 4 组、同目标仅 4 组，均为不同 .lnk 文件、各自独立成条目）。同目标 12 个 .lnk 意味着应用库中同一程序可有多个入口条目，这是 4.3 以 .lnk 路径为标识的既定语义，不算问题。
7. **拼音词典的 exe 体积增量**（必做 1）：空程序 release exe 130,560 字节，加入 pinyin 0.10（plain + heteronym）并建索引后 723,456 字节，增量 592,896 字节 ≈ 579 KB，占方案"约 12 MB"目标的 4.9%，不构成体积问题。

---

## 未验证清单

1. **系统工具的实际启动效果**：任务禁止启动任何快捷方式/程序。"显示桌面 CLSID 指向 Window Switcher"仅有注册表对象名证据，点击后的实际行为未执行。关机/重启/注销/睡眠/清空回收站等有副作用的条目一律未调用（只调用了只读的 IsPwrSuspendAllowed / IsPwrHibernateAllowed）。
2. **多音字错误读音的权威佐证**：判定"tong/qiao/shao/bing 为错误读音"依据的是现代汉语规范读音常识，未引入外部词典数据源做机器比对。
3. **方案 4.5 的其他实现选择**：方案未指定拼音库与匹配语义，探针按"子串匹配 + 全部读音笛卡尔积"实现。若实现改为"全拼/首字母前缀匹配"或引入读音白名单，问题 2/3 的部分现象（误命中集合、变体规模）会不同，但 zsbank/cqbank/vsc 无命中的结论不依赖该选择（这些串在任何拼音变体中都不存在）。
4. **hidden_targets 字段语义**：6.2 正文未定义，示例即含悬空 ID（t-55aa 不在 targets 中），无法验证其预期行为。
5. **6.5 导出/导入的完整流程**："按目标标识匹配当前机器的应用库"需要第二台机器或对应用库做替换模拟，本任务只在模型层验证了往返不丢，未验证跨机匹配逻辑。
6. **W3 报告"运行"CLSID（00104B60C9C1）未注册**已用 reg query 证实，但 DESIGN 正确值（00c04f60b9f0）的点击行为（弹出运行对话框）未实际启动验证。
7. **exe 增量的外推**：579 KB 是独立控制台程序上的测量，未在含 Slint 的 12 MB 完整产物上复测（词典为静态数据，增量应基本一致，但未实测）。
8. **多显示器、DPI、Windows 10 22H2 行为**：不在本攻击面内，且本机为单显示器 100%，无法验证。
