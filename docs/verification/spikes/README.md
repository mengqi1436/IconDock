# 技术验证探针源码

这里是 2026-12-22 技术验证阶段五个探针的源码，2026-12-23 从临时目录搬进仓库。只有源码、配置与锁文件，不含编译产物、构建日志和截图。各自的结论与运行输出在上一层目录的报告里。

| 目录 | 对应报告 | 内容 |
|---|---|---|
| `w1-slint-api/probe` | `../w1-slint-api-report.md` | Slint 1.19.1 的属性用法、`Image::from_rgba8`、托盘组件 |
| `w2-build-matrix/comb-a` 到 `comb-d` | `../w2-build-matrix-report.md` | 四种特性组合的编译矩阵。`comb-d/.cargo/config.toml` 是静态 CRT 的写法 |
| `w3-win32-data/probe` | `../w3-win32-data-report.md` | 快捷方式枚举与解析、AppsFolder 枚举、图标提取、HideIcons、显示器与缩放、中文排序 |
| `g1-runtime-logic/probe` | `../g1-runtime-logic-report.md` | 托盘、全局热键、失焦隐藏、顶边热区、空闲门控 |
| `g2-visual-perf/probe` | `../g2-visual-perf-report.md` | 面板外观、DWM 背景、行分组网格、滚动帧率、唤出延迟、软件渲染对照 |

## 复用时的注意事项

这些探针是用来回答问题的，不是产品代码。搬进产品前要注意：

- **渲染器的指定方式**。`g2-visual-perf` 里的 `BackendSelector` 加 `renderer_name("femtovg")` 是 GPU 渲染器的写法，产品不要照抄。产品只要在 Slint 初始化之前设置环境变量 `SLINT_BACKEND=winit-software`。
- **取前台有两种写法**。`g1-runtime-logic` 的版本只调用 `SetForegroundWindow`。`g2-visual-perf` 的 `win::force_foreground` 在失败时轻点一下 Alt 再重试，更健壮。`interrogate/a2-window-input` 的几个探针里还有加 `AttachThreadInput` 的版本，那是探针从别的全屏窗口抢前台用的，产品不要用。
- **门控函数不进产品**。`wait_user_idle`、手柄检测、模拟输入都是为了"不打扰正在用电脑的人"，与产品功能无关。
- **拼音探针的匹配规则已过时**。`interrogate/a4-model-search` 里的拼音探针是按修订前的规则写的，匹配逻辑要按 `docs/DESIGN.md` 4.5 的六条规则重写。取读音的写法可以参考：首选读音用 `pinyin::ToPinyin`，对 `char` 调 `to_pinyin()`；全部读音用 `pinyin::ToPinyinMulti`，对 `&str` 调 `to_pinyin_multi()`；`plain()` 得到不带声调的写法。依赖写法是 `pinyin = { version = "0.10", features = ["plain", "heteronym"] }`。
- **验签探针里的反面教材**。`interrogate/a3-update-release/probe3-manifest-sign` 的 `verify reserialize` 分支是先重新序列化再验签，清单新增字段时会验签失败。产品只对收到的原始字节验签。
- **图标素材没有搬**。`g2-visual-perf` 的 200 条目网格用的是纯色方块。对抗审查的 `interrogate/a1-launch-icons/g2-icons-probe` 改成从本机提取的 10 张 256 像素 PNG 循环使用，素材当时放在临时目录 `icondock-spike/w3-win32-data/icons/`，属于用户机器上的应用图标，没有放进仓库。

## 怎么编译

各探针是独立的 cargo 项目，不属于仓库的 workspace。在各自的 `probe` 或 `comb-*` 目录下运行：

```bash
"$HOME/.cargo/bin/cargo.exe" build --release
```

仓库根目录的 `rust-toolchain.toml` 会让它们用 msvc 工具链。
