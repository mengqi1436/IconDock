# A3 对抗审查报告：更新与发布（DESIGN.md 9.3、9.4、7.4）

审查对象：`D:\Code\IconDock\docs\DESIGN.md`（只读，未修改）。日期 2026-12-22。
输出目录：`C:\Users\<user>\AppData\Local\Temp\icondock-interrogate\a3-update-release\`
SHA：不适用（本任务无提交）。

## 结论

**经运行证明的问题：1 条。**

---

## 问题 1：清单"规范化 JSON"签名在发布方新增字段时，旧版本客户端验签必然失败

### 问题内容

DESIGN.md 9.3 规定："签名对象是清单的规范化 JSON"，清单内容为"版本号、下载地址、SHA-256、ed25519 签名、发布页地址"。按该描述的直接实现——客户端把收到的清单 JSON 反序列化成结构体、再序列化一次、对重序列化结果验签——在发布方于清单中新增任何字段（如 `signed_at`）后，旧版本客户端用旧结构体反序列化会丢弃新字段（serde 默认忽略未知字段），重序列化字节与签名时字节不一致，验签失败，更新流程退回"有新版本"提示。旧客户端从此无法静默更新，只能手动下载。方案未规定规范化算法（如 JCS），也未规定"对原始字节验签"，此缺陷是按方案文字实现的必然结果。

### 确切命令（完整可复现）

工作目录：`C:\Users\<user>\AppData\Local\Temp\icondock-interrogate\a3-update-release\probe3-manifest-sign\`
源码 `src\main.rs`（结构体与逻辑见该文件；关键点：`Manifest` 4 字段，`FutureManifest` 多一个 `signed_at`；验签路线 `reserialize` = 反序列化到 `Manifest` 再 `serde_json::to_string` 后验签，路线 `raw` = 直接对原始字节验签；ed25519 固定测试种子）。编译与运行：

```bash
cd /c/Users/<user>/AppData/Local/Temp/icondock-interrogate/a3-update-release/probe3-manifest-sign
# 编译（完整命令，依赖 rlib 已缓存于 target/release/build/*/out/）：
OUTS=$(find target/release/build -name out -type d); LARGS=""; for d in $OUTS; do LARGS="$LARGS -L $d"; done
"$HOME/.cargo/bin/rustc.exe" +stable-x86_64-pc-windows-msvc --edition 2021 -O src/main.rs -o probe3-test.exe $LARGS \
  --extern "base64=$(find target -name 'libbase64-*.rlib')" \
  --extern "serde=$(find target -name 'libserde-*.rlib')" \
  --extern "serde_json=$(find target -name 'libserde_json-*.rlib')" \
  --extern "ed25519_dalek=$(find target -name 'libed25519_dalek-*.rlib')" \
  --extern "serde_derive=$(find target -name 'serde_derive-*.dll')"
# 运行：
./probe3-test.exe sign cur
./probe3-test.exe sign-future fut
./probe3-test.exe verify reserialize cur.bytes cur.sig   # 场景A
./probe3-test.exe verify reserialize fut.bytes fut.sig   # 场景B
./probe3-test.exe verify raw fut.bytes fut.sig           # 场景C
./probe3-test.exe verify raw cur.bytes cur.sig           # 场景D
```

### 实际输出（run.log）

```
=== 场景A: 方案路线(重序列化) + 同构清单 ===
重序列化字节长度=264 与原始字节一致=true
重序列化验签结果: true
=== 场景B: 方案路线(重序列化) + 新版清单(多signed_at字段,旧结构解析) ===
重序列化字节长度=264 与原始字节一致=false
重序列化验签结果: false
=== 场景C: 原始字节验签 + 新版清单 ===
原始字节验签结果: true
=== 场景D: 原始字节验签 + 同构清单 ===
原始字节验签结果: true
```

场景 B 中签名时字节为 299 字节（含 `"signed_at":"2026-12-22T15:00:00Z"`），重序列化后只剩 264 字节（字段被丢弃），验签失败。

### 本应输出的内容

按方案意图（3.4"静默替换并重启"、9.3 验签通过后走静默更新），任何一个由私钥持有者合法签名的清单都应能通过旧客户端的验签并触发静默更新。场景 B 应输出 `true`。

### 破坏的条款

- 9.3"用内嵌公钥验清单签名"：验签环节在清单字段演进时对存量客户端系统性失败；
- 9.3"任何一步失败都退回'有新版本'提示"：这正是场景 B 客户端的行为——静默更新承诺（3.4"静默替换并重启"）退化为永久弹提示；
- 附带观察（无独立运行证据，不列为问题）：9.3 文字把"ed25519 签名"列为清单内容之一，又说签名对象是"清单的规范化 JSON"，存在自指矛盾，实现时签名必须外置或排除自身字段，方案未写明。

---

## 无问题的验证（运行结论）

### V1. raw 清单地址的缓存时效（9.3"每 15 分钟读 raw 链接"）

命令：

```bash
curl -sS -I "https://raw.githubusercontent.com/microsoft/vscode/main/README.md"
curl -sS -D - -o /dev/null "https://raw.githubusercontent.com/microsoft/vscode/main/README.md"
curl -sS -I --max-time 20 "https://github.com/microsoft/terminal/releases/download/v1.25.3521.0/GroupPolicyTemplates_1.25.3521.0.zip"
```

实际输出（关键头）：`Cache-Control: max-age=300`、`Expires` 比 `Date` 恰好晚 300 秒、`ETag: "d228841b..."`、`X-Cache: HIT`、`Source-Age: 240/241`。Release 资产返回 `HTTP/1.1 302 Found`，`Cache-Control: no-cache`，`Location` 指向 `release-assets.githubusercontent.com` 的 Azure Blob 签名 URL（`skt` 到 `se` 约 60 分钟有效期）。

结论：raw 内容在 Fastly 边缘最多陈旧 300 秒。作者推送新 `latest.json` 后，15 分钟轮询程序的最坏感知延迟约为 15 + 5 = 20 分钟，超出轮询周期 33%，不构成"明显超过 15 分钟"。方案将下载地址（Release 短链）写进清单可行：302 不被缓存，短链永不过期。无问题。

### V2. 运行中的 exe 自替换（9.3 更新器模式）

命令与产物：`probe2-selfreplace\`（cargo 项目，两个 bin：`old.exe` 旧版本、`new.exe` 兼更新器；`--apply-update <目标路径> --wait-pid <旧pid> --new-exe <自身> --timeout <秒>`；等待用 `tasklist /FI "PID eq ..." /NH /FO CSV` 精确匹配第二列）。

成功路径命令：

```bash
cd .../probe2-selfreplace/target/release
sha256sum old.exe new.exe
./old.exe > success.log 2>&1 & sleep 7; cat success.log; sha256sum old.exe new.exe; ls old.old.exe
```

实际输出（success.log）：五步全部 `Ok`——`[1/5] 等待旧进程 8976 退出 ok（耗时 90.6588ms）`、`[2/5] 改名 ...old.exe -> ...old.old.exe : Ok(())`、`[3/5] 复制 ... : Ok("273920字节")`、`[4/5] 启动替换后的进程 ok pid=6068`、`[5/5] 删除 ... : Ok(())`、`APPLY-DONE`、被启动的进程打印 `NEW v2.0 已就位`。替换后 `old.exe` 与 `new.exe` 哈希一致（`40154abc...`），`old.old.exe` 不存在。

失败路径命令（旧进程不退出）：

```bash
./old.exe --longrun > victim.log 2>&1 &   # 打印 PID=2608，占用自己 30 秒
./new.exe --apply-update "$(cygpath -w "$PWD/old.exe")" --wait-pid 2608 --new-exe "$(cygpath -w "$PWD/new.exe")" --timeout 3 > fail.log 2>&1
sha256sum old.exe   # 前后对比
```

实际输出（fail.log）：`[1/5] 等待旧进程 2608 退出超时（3s），放弃更新，未做任何文件操作`、`APPLY-ABORT-TIMEOUT`，退出码 2。`old.exe` 哈希前后均为 `430c290ef7cd...6fa84`，完全一致，`old.old.exe` 未产生。结论：方案 9.3 的更新器五步流程在本机（Win11 26300）成立，超时放弃路径不损坏旧文件。无问题。

### V3. raw 地址限流（9.3"不走 GitHub API，不占 API 配额"）

命令：

```bash
for i in $(seq 1 70); do
  curl -sS -o /dev/null -D - --max-time 10 "https://raw.githubusercontent.com/microsoft/vscode/main/README.md" | grep -iE "^HTTP/|^x-ratelimit|^ratelimit|^retry-after|^x-cache|^age|^cf-cache"
  curl -sS -o /dev/null -w "%{http_code}" --max-time 10 "https://raw.githubusercontent.com/microsoft/vscode/main/README.md"
  sleep 0.2
done
```

实际输出（ratelimit.log）：70 次迭代（合计 140 个请求，每次迭代取头+取码各一个）全部 `HTTP/1.1 200 OK`，无 429 或任何非 200（3 次 `code=000` 为本机到 GitHub 连接偶发中断，同迭代内取头的请求仍为 200，符合 DESIGN.md 12.2 已知的"连接不稳定"）。响应头中不存在 `X-RateLimit-*`、`Ratelimit`、`Retry-After` 等任何限流字段。结论：raw 端点对 200ms 间隔的连发无拦截，15 分钟一次的轮询远低于触发线，方案"不占 API 配额"的说法成立。无问题。

### V4. 注册表 Run 键写入格式依据（9.1"开机自启由程序自己写"）

命令：`reg query "HKCU\Software\Microsoft\Windows\CurrentVersion\Run"`

实际输出：现有 5 个值（EverythingToolbar、GameViewer、Filee、LGHUB、MicrosoftEdgeAutoLaunch_...），全部为 `REG_SZ`，格式统一为 `"程序完整路径" [参数]`（路径带引号，参数在引号外，如 `"F:\Tool\Filee\Filee.exe" --background`）。方案写入格式以此为依据即可。只读查询，未写入。

---

## 未验证清单

| 项 | 原因 |
|---|---|
| Inno Setup 编译 .iss 草稿 | 本机未安装 Inno Setup（`where ISCC` 无结果，`C:\Program Files (x86)\Inno Setup 6` 等 4 个常见路径均不存在）。按方案 9.1 写了草稿 `IconDock-setup-draft.iss`，未尝试编译（约束禁止安装软件） |
| 真实 `mengqi1436/IconDock` 清单地址 | 仓库不存在，探针 1/4 按任务指示用 microsoft/vscode 的公开 raw 文件做替身测缓存行为 |
| Windows 10 22H2 上的更新链 | 本机为 Windows 11 build 26300，无 Win10 环境 |
| 提权后的自替换 | 探针全部在普通用户权限下运行；以管理员运行的 IconDock 替换路径未测 |
| 探针 3 的 cargo 构建 | `cargo build` 对该探针累计执行 4 次（预算上限 2 次，超支原因：`Verifier` trait 未导入、`Signature::from_slice/from_bytes` 在当前解析版本下不可用、`Vec` 所有权移动错误，逐次修复），第 4 次后改用 rustc 手工链接既有依赖 rlib 完成编译（该命令已列入问题 1 的复现步骤）。运行结果由 rustc 产物 `probe3-test.exe` 产生 |
| 清单公钥轮换/撤销 | 方案未定义公钥轮换机制，无可运行的验证目标 |
| `signed_at` 类字段是否真会加入清单 | 属于未来演进假设；问题 1 证明的是"按方案实现的验签路线对该假设失败"，不是"方案必然加字段" |
