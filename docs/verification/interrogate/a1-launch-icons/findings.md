# A1 对抗审查报告：条目启动与图标渲染（定稿）

审查对象：D:\Code\IconDock\docs\DESIGN.md 第 4.3、4.8、6.4、7.4 节及第 1 节目标。
输出目录：C:\Users\<user>\AppData\Local\Temp\icondock-interrogate\a1-launch-icons\
环境：Windows 11 build 26300，2560x1440，缩放 100%，Git Bash，cargo 1.100.1（+stable-x86_64-pc-windows-msvc），windows crate 0.101，slint 1.19.1。

SHA：不适用。

## 结论：无经运行证明的问题

两个已完成运行验证的必做项（.lnk 按文件本身启动、更新器依赖链 + 静态 CRT）均与方案描述一致，未发现可由运行证明的缺陷。两个 GUI 必做项（商店应用启动、PNG 图标软渲染成本）被空闲门控按设计拦截，如实记为 BLOCKED，进"未验证"清单，不写成问题。

**2026-12-23 补跑**：PNG 图标软渲染成本一项已放行并完成，结果见文末"补跑记录"，它不构成方案问题：隐藏态私有 10.2 MB，滚动锁定 60 帧。商店应用启动一项当时仍在排队。原始输出在仓库 `docs/verification/rerun-a1-png-icons.txt`。

## 运行记录

### R1. 按 .lnk 文件本身启动（必做 1）——通过，附带一条错误码观察

探针：`probe-launch`（源码 `probe-launch/src/main.rs`，子命令 `lnk`）。
命令：

```
cd C:/Users/<user>/AppData/Local/Temp/icondock-interrogate/a1-launch-icons/probe-launch
./target/release/probe-launch.exe lnk
```

探针行为：用 IShellLinkW + IPersistFile::Save 在 `run-lnk/` 生成三个 .lnk：
- case_a.lnk → `C:\Windows\System32\cmd.exe`，参数 `/c echo ok><绝对路径>\marker_a.txt`，启动方式 ShellExecuteExW（lpFile 传 .lnk 文件本身路径），cmd 以 SW_HIDE 运行（无可见窗口）
- case_b.lnk → 同上，参数 `/c echo ok>marker_b.txt`（相对路径），.lnk 工作目录 `run-lnk\wd_b`
- case_c.lnk → `C:\icondock-nonexistent-dir\target_missing.exe`（不存在），加 SEE_MASK_FLAG_NO_UI

实际输出（关键行）：

```
生成结果 a=true b=true c=true（错误：None None None）
读回 case_a.lnk：参数="/c echo ok>C:\\...\\run-lnk\\marker_a.txt"，工作目录=""
读回 case_b.lnk：参数="/c echo ok>marker_b.txt"，工作目录="C:\\...\\run-lnk\\wd_b"
case_a: ShellExecuteExW ok=true get_last_error=0 等到进程退出=Some(true)
case_a marker_a.txt 存在，内容="ok\r\n"，trim 后 == "ok" → true
case_b: ShellExecuteExW ok=true get_last_error=0 等到进程退出=Some(true)
case_b wd_b\marker_b.txt 存在，内容="ok\r\n"，trim 后 == "ok" → true
case_b：.lnk 所在目录无 marker_b.txt（排除假阳性）
case_c: ShellExecuteExW ok=false get_last_error=1223 等到进程退出=None
```

结论：
- (a) 成立：按 .lnk 本身启动可行，参数执行正确，marker 内容正确（按方案意图应输出 ok=true 且文件生成 → 实测一致）。
- (b) 成立：.lnk 内的工作目录被 ShellExecuteExW 尊重，相对路径写到工作目录而非 .lnk 所在目录。方案 7.4"快捷方式传 .lnk 文件本身的路径，由系统解析"对参数与工作目录语义没有损失。
- (c) 观察（不构成已证明的问题）：目标不存在的 .lnk 在 SEE_MASK_FLAG_NO_UI 下 ShellExecuteExW 返回失败，GetLastError = **1223（ERROR_CANCELLED）**，不是 ERROR_FILE_NOT_FOUND(2)。按方案意图，启动一个失效条目本应得到明确的"目标不存在"类错误；实测只得到语义为"取消"的错误码。这不否定方案明文条目（方案未规定启动失败的错误码语义，6.3 的失效判定是启动前扫描），但意味着"失效条目被误点击"的反馈完全依赖 6.3 的启动前预判，启动层无法兜底。

### R2. 商店应用两种启动方式（必做 2）——BLOCKED: user active

探针已编译并两次尝试运行（含按调整后门控 v4 的最终一次），均未通过门控，计算器从未弹出。最终一次输出（完整日志见会话记录）：

```
[gate] 门控 v4 启动：键鼠空闲>=45s + 前台非全屏 + 手柄无输入（已连接手柄 0 个），上限 20 分钟
[gate] 重置空闲计时: 前台全屏窗口（类名 waApplication Window）   （持续重复）
BLOCKED: user active
```

拦截原因：20 分钟内前台始终是全屏窗口（类名 `waApplication Window`），"键鼠连续空闲 45 秒"与"前台非全屏"从未同时满足。按门控设计如实停止（打印 BLOCKED: user active），未绕过。

### R3. 200 个真实 PNG 图标在软件渲染下的成本（必做 3）——2026-12-22 BLOCKED: user active；2026-12-23 补跑完成，见文末

探针已编译并尝试运行（门控 v4），同样未放行，面板从未显示：

```
[gate] 门控 v4 启动：…上限 20 分钟
[gate] 重置空闲计时: 前台全屏窗口（类名 waApplication Window）
BLOCKED: user active
```

拦截原因同 R2。结果数据（显示态工作集/私有、滚动 2 秒帧数与 CPU 增量、唤出延迟中位数）无法产出。方案的隐藏态私有 20 MB 目标、6.4 的内存成本模型（"不在内存里保留 256 像素原图"）与 12.2 的"真实图标滚动成本"风险均维持原状，未获运行证据，也未获反证。

### R4. 更新模块依赖链 + 静态 CRT（选做 4）——全部成立，未发现方案问题

探针：`updater-probe`（源码 `updater-probe/src/main.rs`），依赖 ureq 3（rustls）、serde_json、sha2 0.10、ed25519-dalek 2，`.cargo/config.toml` 写入 `rustflags = ["-C", "target-feature=+crt-static"]`。
命令：

```
cd C:/Users/<user>/AppData/Local/Temp/icondock-interrogate/a1-launch-icons/updater-probe
"$HOME/.cargo/bin/cargo.exe" +stable-x86_64-pc-windows-msvc build --release
./target/release/updater-probe.exe
ldd target/release/updater-probe.exe | sort -u
```

实际输出（关键行）：

```
GET raw 文件：status=200 OK，body_len=3304
ed25519：验签（原文）=true，验签（篡改应拒绝）=true
sha256 hex=0569a086...；serde_json 解析 version=1.2.0 url=https://example.com/IconDock.exe
ldd: KERNEL32.DLL / KERNELBASE.dll / RPCRT4.dll / WS2_32.dll / bcryptprimitives.dll / ntdll.dll / ucrtbase.dll
```

结论：rustls HTTPS GET 成功；ed25519 签名验签与篡改拒绝正常；静态 CRT 下无 VCRUNTIME140.dll，导入全部为系统自带 DLL（ucrtbase.dll 为系统内置 UCRT，与方案 W2 验证描述一致）。方案 9.3/7.4 的更新依赖链与 +crt-static 兼容。

## 未验证清单

1. **必做 2：商店应用两种启动方式**（ShellExecuteExW 的 `shell:AppsFolder\包!ID` 与 IApplicationActivationManager::ActivateApplication）。未验证原因：BLOCKED——门控五次运行窗口内（含 v4 调整后的 20 分钟窗口）前台始终是全屏窗口（类名 waApplication Window），键鼠 45 秒空闲从未与之同时满足；按门控设计停止，未绕过。
2. **必做 3：200 个 256px PNG 图标在软件渲染下的显示态内存、滚动帧数/CPU、唤出延迟**。未验证原因：同上 BLOCKED，面板从未显示，无任何测量数据。（**2026-12-23 已补跑，结果见文末。**）
3. **选做 5：对 .lnk 使用 runas 动词**。未验证原因：任何 runas 调用必然弹 UAC（方案 4.8 自认"每次都会弹 UAC"），任务禁止弹出 UAC，无法在不违反约束的前提下运行证明。
4. **MSI 广告快捷方式（目标为空的 .lnk）按 .lnk 本身启动**。未验证原因：无法合成真实的 IDLIST 型广告快捷方式；R1 的 case_c 只覆盖"目标路径非空但不存在"形态。方案 12.2 已自列该项为"M2 补测"。
5. **Windows 10 22H2 上的启动路径**。未验证原因：本机只有 Windows 11 build 26300。

## 待空闲时补跑

以下两个探针已编译完成，门控已按任务调整（v4：键鼠连续空闲 45 秒 + 前台非全屏 + 手柄无输入，上限 20 分钟；不注入输入故无提升权限检查）。在用户退出全屏、停止操作 45 秒后直接前台运行即可，无需重新编译。

**探针一：商店应用两种启动方式（必做 2）**

- 产物：`C:\Users\<user>\AppData\Local\Temp\icondock-interrogate\a1-launch-icons\probe-launch\target\release\probe-launch.exe`
- 命令（Git Bash）：

```
cd "C:/Users/<user>/AppData/Local/Temp/icondock-interrogate/a1-launch-icons/probe-launch"
./target/release/probe-launch.exe store
```

- 产出（全部打印到 stdout，无文件产物）：启动日志 `[gate] 门控 v4 启动…`；放行后依次执行方式一（ShellExecuteExW，lpFile=`shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App`）与方式二（IApplicationActivationManager::ActivateApplication），打印两次调用的返回值/错误码、发现并确认的计算器进程 PID 列表、立即终止的确认；计算器窗口每次弹出一至两秒后被终止。门控 20 分钟不放行则打印 `BLOCKED: user active` 并以退出码 3 结束（不弹任何窗口）。

**探针二：200 个真实 PNG 图标在软件渲染下的成本（必做 3）**

- 产物：`C:\Users\<user>\AppData\Local\Temp\icondock-interrogate\a1-launch-icons\g2-icons-probe\target\release\g2probe.exe`
- 命令（Git Bash）：

```
cd "C:/Users/<user>/AppData/Local/Temp/icondock-interrogate/a1-launch-icons/g2-icons-probe"
./target/release/g2probe.exe
```

- 产出（全部打印到 stdout，无文件产物）：门控日志；放行后 720x520 无边框面板显示约 25 秒（总运行 < 60 秒，软件渲染固定为 `SLINT_BACKEND=winit-software`，代码内设置）；打印显示态工作集/私有内存（步骤 1）、滚动 3 次 x 2 秒（16ms/6px）各次帧数、帧间隔、CPU 增量及中位数、唤出延迟 5 次明细与中位数（步骤 3）、最终隐藏态工作集/私有内存（步骤 4），末尾以 `=== 汇总（软件渲染 + 200 个 256px PNG 图标，显示 64x64）===` 输出对照行（对照纯色方块：显示态 27.3/6.7 MB、滚动 125 帧/0.078 秒、唤出中位 5.6 ms、隐藏态目标 20 MB）。图标素材为 `C:\Users\<user>\AppData\Local\Temp\icondock-spike\w3-win32-data\icons\` 下 10 张 256x256 PNG（lnk_00..lnk_04、store_00..store_04）循环，每条目独立 `Image::load_from_path` 加载，显示 64x64。门控不放行同样打印 `BLOCKED: user active` 退出码 3。

## 补跑记录（2026-12-23）

主代理用会话外的串行脚本在空闲门控放行后补跑，各探针只跑一次。放行条件与原门控一致。

### 探针二：200 个真实 PNG 图标在软件渲染下的成本——完成

- 第 4 次尝试放行（前 3 次各等满 20 分钟，用户一直在全屏程序里）。放行时前台不是全屏窗口。
- 运行期间本机没有编译进程在跑，数据没有受构建负载干扰。
- 实际输出（汇总部分，完整输出见 `docs/verification/rerun-a1-png-icons.txt`）：

```
内存-显示态:   工作集 30.4 MB，私有 9.9 MB（对照纯色方块: 27.3 / 6.7 MB）
内存-隐藏态:   工作集 30.6 MB，私有 10.2 MB（方案第 1 节目标: 隐藏态私有 <= 20 MB）
唤出延迟（us）: [2798, 4577, 3109, 2606, 3831]；中位数 3109 us（3 ms）；最大 4577 us（4 ms）（对照纯色方块中位 5.6 ms）
滚动（3 次中位数）: 帧数 125 / 2 秒，平均帧间隔 16.00 ms，CPU 增量 0.156 秒（对照纯色方块: 125 帧、0.078 秒）
```

结论：
- 方案第 1 节的隐藏态私有内存 20 MB 目标成立，余量约一倍；唤出延迟中位 3.1 毫秒，远在 20 毫秒以内。
- 滚动三次都锁定 60 帧，没有掉帧。真实图标的滚动 CPU 约为纯色方块的两倍（2 秒滚动用 0.156 秒对 0.078 秒），绝对值是滚动时约占单核 8%。
- 6.4 的"不在内存里保留 256 像素原图"仍然值得做：这个探针是每个条目独立加载一张 256 像素原图，是最费的做法；产品按显示尺寸缓存后应当更省。
- 解读时要注意三点：隐藏后只静置了 3 秒就采样，工作集还没回落，应以私有内存为准；显示面板后 `SetForegroundWindow` 没有拿到前台（当时前台是别的程序），不影响内存与帧率数据，但说明从后台唤出时取前台需要兜底；200 个条目用的是 10 张图标循环。

## 预算与过程说明

- 探针共 3 个：probe-launch（必做 1+2）、g2-icons-probe（必做 3，robocopy 复制 g2 探针后改造，target 复用增量编译）、updater-probe（选做 4）。
- 构建次数：probe-launch 3 次 + 门控 v4 调整 1 次；g2-icons-probe 2 次 + 门控 v4 调整 1 次；updater-probe 2 次。超出的构建均由任务方明示的门控调整或 windows 0.101 实际 API 布局（ShellExecuteExW 返回 Result、大写方法名 SetPath/GetArguments、SHELLEXECUTEINFOW 需 Win32_System_Registry feature）导致。
- GUI 门控：逐字复制 g1 探针 wait_user_idle，后按任务调整去掉提升权限检查、上限 60 分钟改 20 分钟；被拦截时如实打印 `BLOCKED: user active`，从未绕过、从未在门控未放行时显示任何窗口。
- 运行机制备注：ZCode 后台任务多次被环境停止（门控等待期间），后改用 PowerShell Start-Process 启动脱离会话的探针链；最终按用户指令全部前台阻塞运行并收尾，所有探针进程已终止。
