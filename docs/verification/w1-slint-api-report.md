# IconDock W1：能力 → Slint API 对照报告

- 验证版本：slint = "=1.19.1"（含 i-slint-* 1.19.1、winit 0.30.13、muda 0.21.1、raw-window-handle 0.6.2、windows 0.62.2）
- 验证方式：通读 registry 源码 + 编译示例项目（只编译，未运行 GUI）
- 示例项目：`C:\Users\<user>\AppData\Local\Temp\icondock-spike\w1-slint-api\probe\`（`cargo +stable-x86_64-pc-windows-msvc build` 通过，零警告；日志 `probe\build.log`）
- 源码根目录（下文 `$R`）：`C:\Users\<user>\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f`
- SHA：不适用

---

## 1. SystemTrayIcon（托盘图标）

**.slint 写法**（顶级组件，不能放进 Window 里）：
```slint
export component DockTray inherits SystemTrayIcon {
    icon: @image-url("icon.png");     // 自定义 Image，可为 Rust 侧喂的 image 属性
    tooltip: "IconDock";
    title: "IconDock";                // Windows 上无可见效果
    callback quit();
    clicked => { /* 左键单击 */ }
    Menu { MenuItem { title: "Quit"; activated => { root.quit(); } } }
}
```
- 属性：`icon: image`、`tooltip: string`、`visible: bool`（默认 true，false = 注销图标）、`title: string`（Windows 无效果）。定义：`$R\i-slint-compiler-1.19.1\builtin_elements.rs:4237-4261`
- 回调：**左键单击 = `clicked`**；**右键单击没有独立回调**，右键打开附带的 `Menu`。平台表（builtin_elements.rs:4252-4256）明确：Windows 上"Invoked on a left-click of the icon. Right-click opens the menu."
- 图标可用自定义 `Image`（in property <image> icon，绑定 Rust 侧喂的图即可；"tray icon is only created once a non-empty image has been assigned"，builtin_elements.rs:4239-4241）
- `Menu` 子元素规则：最多一个、不能在 `for` 里；菜单树是响应式的（属性变化会重建平台菜单）；托盘菜单里的 `shortcut` 被忽略（builtin_elements.rs:4307-4330）
- **Windows 实现文件**：`$R\i-slint-core-1.19.1\items\system_tray\windows.rs`（475 行），直接调 `Shell_NotifyIconW`（windows.rs:29-30），消息循环里 `WM_RBUTTONUP/WM_CONTEXTMENU` → 弹菜单（windows.rs:269）、`WM_LBUTTONUP` → `clicked`（windows.rs:274-277）；Slint `Image` → `HICON` 经 32bpp BGRA DIB（windows.rs:369-370）。平台选择：`$R\i-slint-core-1.19.1\items\system_tray.rs:37-53`
- feature：`system-tray` 在 slint 默认 features 里（`$R\slint-1.19.1\Cargo.toml.orig:23-31`，转发定义 ：91）
- 限制：SystemTrayIcon 根组件生成的 API 无 `window()`、无 `run_event_loop()`；`show()/hide()` 是 `visible` 属性的别名（builtin_elements.rs:4309-4326 文档表）；与 Window 不共享 globals，每个实例一份拷贝（builtin_elements.rs:4302-4305）；实例销毁时托盘图标消失
- 编译期注意：`export struct` 等类型须先声明后引用

## 2. 原生右键菜单（ContextMenuArea / muda）

**.slint 写法**：
```slint
ContextMenuArea {
    Menu {
        MenuItem { title: "Settings"; activated => { } }
        MenuSeparator {}
        Menu { title: "Find"; MenuItem { title: "Find Next"; } }   // 子菜单
    }
}
```
- 元素定义：`ContextMenuArea`（`$R\i-slint-compiler-1.19.1\builtin_elements.rs:2213-2229`）、`Menu`（:2013-2031）、`MenuItem`（:1971-1986：`title`、`enabled`、`checkable`、`checked`、`shortcut`、`icon`、`activated` 回调）、`MenuSeparator`（:2004-2012）
- 编程式弹出：`ContextMenuArea.show(position: Point)` 回调当函数用；关闭：`close()`；启用开关：`enabled`（builtin_elements.rs:2218-2228）
- Windows 原生菜单后端：`$R\i-slint-backend-winit-1.19.1\muda.rs`（1112 行，muda 0.21.1）。Windows 分支调 `show_context_menu_for_hwnd`（muda.rs:405-415），从 `RawWindowHandle::Win32` 取 hwnd
- **所需 feature**：无需额外 feature。默认 features 已含 muda：selector 的 backend-winit 依赖固定带 `features = ["default", "muda"]`（`$R\i-slint-backend-selector-1.19.1\Cargo.toml.orig:125`）；winit 后端 build.rs 设 cfg 别名 `muda = { all(feature = "muda", windows|macos) }`（`$R\i-slint-backend-winit-1.19.1\build.rs:22`）。顶层 slint crate 没有名为 muda 的 feature，但默认链条 `backend-default → backend-winit → i-slint-backend-winit(default, muda)` 会自动开启
- Windows 特例：带 MenuBar（muda 菜单栏）的窗口会强制 `with_transparent(false)`（winitwindowadapter.rs:748-752，issue #8793）；仅 MenuBar 受影响，ContextMenuArea 不影响透明

## 3. 窗口显隐与事件循环

**Rust 写法**：
```rust
main_window.show()?;                       // slint::ComponentHandle::show
main_window.hide()?;                       // 或 slint::ComponentHandle::hide
let _ = window.window().hide();            // slint::Window::hide
slint::run_event_loop()?;                  // 常驻
slint::run_event_loop_until_quit()?;       // daemon 模式
slint::quit_event_loop();
```
- `Window::show/hide`：`$R\i-slint-core-1.19.1\api.rs:508-516`
- **hide 后 run_event_loop 是否继续**：继续。`run_event_loop()` 退出条件是"最后一个窗口关闭且最后一个可见托盘图标隐藏，或 quit_event_loop() 被调"（`$R\slint-1.19.1\lib.rs:261-268` 文档原文："A visible `SystemTrayIcon` keeps the loop alive on its own"）。Windows 上 `hide()` 只做 `set_visible(false)`，窗口句柄不销毁（`$R\i-slint-backend-winit-1.19.1\winitwindowadapter.rs:1867-1988`，Windows 分支落至 ：1986 `set_visible(false)`）；事件循环本身由 `quit_event_loop` 发 `CustomEvent::Exit` 结束（event_loop.rs:34-35、178），窗口隐藏不触发退出
- `run_event_loop_until_quit()`：无可见窗口/托盘也不退出，适合 daemon 场景（slint lib.rs:271-279；实现是 `set_event_loop_quit_on_last_window_closed(false)`）
- **IconDock 结论**：托盘可见 + `run_event_loop()` 即可常驻；无需 until_quit

## 4. 无边框 / 置顶 / 拖动窗口 / 边缘调整大小

**.slint 写法**（均写在 Window 根上）：
```slint
export component Panel inherits Window {
    no-frame: true;                // 无边框
    always-on-top: true;           // 置顶
    resize-border-width: 6px;      // 无边框窗口边缘拖拽调整大小的热区宽度（winit 专属，默认 0）
    Rectangle {
        height: 32px;
        WindowMoveArea {}          // 自绘标题栏拖动区
    }
}
```
- 属性定义：`no-frame`（builtin_elements.rs:2289）、`resize-border-width`（:2290-2295，文档注明 winit-only）、`always-on-top`（:2260）、`WindowMoveArea`（item :2335-2340，element :2341-2383）
- 应用到 winit：`set_decorations(!window_item.no_frame())`（winitwindowadapter.rs:2158）、`set_window_level(AlwaysOnTop/Normal)`（:2173-2181）
- 拖动：`WindowMoveArea` → `WindowAdapterInternal::start_window_move()` → `winit_window.drag_window()`（winitwindowadapter.rs:2309-2313）
- 边缘 resize：`$R\i-slint-backend-winit-1.19.1\drag_resize_window.rs`——`handle_cursor_move_for_resize`（:13-27）在 `!window.is_decorated() && window.is_resizable()` 时按 `resize-border-width × scale_factor` 判定 8 个方向并换光标；`handle_resize`（:29-36）调 winit `drag_resize_window`
- **Windows 限制**：`resize-border-width` 默认 0（不写就没有边缘 resize 热区）；winit 文档级限制未在源码中发现其他 Windows 特有禁止项；`WindowMoveArea` 声明支持 "winit on Windows, macOS, X11, Wayland; Qt"（builtin_elements.rs:2349-2351）
- 注意：`no-frame` 时窗口默认不可通过系统方式移动，必须自备 WindowMoveArea

## 5. 窗口位置 / 尺寸读写与像素换算

**Rust 写法**：
```rust
window.set_position(slint::WindowPosition::Logical(slint::LogicalPosition::new(100.0, 80.0)));
window.set_size(slint::WindowSize::Logical(slint::LogicalSize::new(480.0, 320.0)));
let pos: slint::PhysicalPosition = window.position();
let size: slint::PhysicalSize = window.size();
let sf: f32 = window.scale_factor();      // 物理像素 = 逻辑像素 × sf
```
- API（`$R\i-slint-core-1.19.1\api.rs`）：`scale_factor()` :541、`position()` :547、`set_position()` :554、`size()` :561、`set_size()` :567
- 类型（同文件）：`LogicalPosition` :32、`PhysicalPosition` :70、`WindowPosition`（enum Physical/Logical，带 `to_physical(sf)`）:110、`LogicalSize` :132（`from_physical`/`to_physical` :156-171）、`PhysicalSize` :174、`WindowSize` :212
- 语义：position 含窗口框（物理屏幕坐标）；size 不含窗口框（物理像素）；`set_position(impl Into<WindowPosition>)` 直接收 `LogicalPosition`/`PhysicalPosition`（From 派生）
- winit 侧实现：`WinitWindowAdapter::position/set_position/set_size/size`（winitwindowadapter.rs:2076-2119）；隐藏未重建时 set_position 会先落到缓存的 WindowAttributes
- **Windows 限制**：无（Wayland 才有 set_position 不可用的限制，api.rs:556 文档注明）

## 6. 失焦事件（on_winit_window_event）

**Rust 写法**：
```rust
use slint::winit_030::{EventResult, WinitWindowAccessor};
main_window.window().on_winit_window_event(|_win, event| {
    if let slint::winit_030::winit::event::WindowEvent::Focused(focused) = event {
        // focused: &bool
    }
    EventResult::Propagate   // 或 PreventDefault 拦截
});
```
- 签名：`fn on_winit_window_event(&self, callback: impl FnMut(&slint::Window, &winit::event::WindowEvent) -> EventResult + 'static)`（`$R\i-slint-backend-winit-1.19.1\lib.rs:1184-1190`；impl :1297-1313）
- **注意**：1.19 没有 `WinitWindowEvent::Focused` 这个自定义枚举形态 —— 直接用 winit 原生 `winit::event::WindowEvent::Focused(bool)`（winit-0.30.13 event.rs）。`WinitWindowEventResult` 只是 `EventResult` 的废弃别名（`$R\i-slint-backend-winit-1.19.1\lib.rs:744-746`）。`EventResult` 定义：lib.rs:68-74
- **所需 feature**：`unstable-winit-030`（`slint = { version = "~1.19", features = ["unstable-winit-030"] }`；定义 `$R\slint-1.19.1\Cargo.toml.orig:309`），trait 与 winit re-export 在 `slint::winit_030` 模块（slint lib.rs:674-747）
- **回调里改 UI 状态是否安全**：安全。回调在 winit 事件循环线程（主线程）内、事件分发给 Slint 元素之前被调用（winitwindowadapter.rs:1462-1478 `dispatch_winit_window_event`），同线程直接改属性/模型无竞争；返回 `PreventDefault` 可拦截该事件不让 Slint 处理
- 另有 `with_winit_window(|w| ...)` 同步借用、`winit_window()` future、`dispatch_winit_window_event` 重放（lib.rs:1172-1181、1192-1229）
- 资源管理器拖文件进窗口（见项 12）也走这个回调：`WindowEvent::DroppedFile(PathBuf)/HoveredFile/HoveredFileCancelled`

## 7. 透明窗口

**结论：Windows 上可行，但必须用 GPU 渲染器（femtovg/skia）；软件渲染器退化为不透明。**
- **创建时默认允许透明**：`WinitWindowAdapter::window_attributes()` 以 `WindowAttributes::default().with_transparent(true).with_visible(false)` 创建（winitwindowadapter.rs:956-957），Windows 无覆盖
- `subclass_window_for_transparent_erase`（winitwindowadapter.rs:193-258）：Windows 上子类化窗口过程，当渲染器 `presentation_may_use_transparency()` 为真时把 `WM_ERASEBKGND` 清成黑色（保持 alpha 合成正确），解决 winit 无背景刷导致的白底/残影（注释 ：195-201）
- 各渲染器声明：femtovg `#[cfg(target_os = "windows")] fn presentation_may_use_transparency() -> true 转发`（renderer/femtovg.rs:263-266）；skia 同（renderer/skia.rs:209-212）；**软件渲染器未覆写 → 默认 false**（winit 后端 lib.rs:89-91 trait 默认实现），且其 softbuffer 呈现路径把每像素写成 `0xff000000 | r<<16 | g<<8 | b`——alpha 恒 0xff（renderer/sw.rs:139-146）
- **圆角外透明**：根 Window `background: transparent;` + 圆角 Rectangle（`border-radius`）。背景是 brush，不强制不透明（`@sc in property <brush> background`，builtin_elements.rs:2272；OnlyInSC 提示仅 Slint 编译器/嵌入式场景要求不透明）。示例项目已按此写法编译通过
- 例外：Windows 上若窗口带 muda MenuBar 则强制不透明（winitwindowadapter.rs:748-752）

## 8. 拿 HWND（raw-window-handle-06）

**Rust 写法**：
```rust
use raw_window_handle::HasWindowHandle as _;
let hwnd = panel.window().window_handle()
    .window_handle().ok()
    .map(|h| match h.as_raw() {
        raw_window_handle::RawWindowHandle::Win32(w) => w.hwnd.get() as *mut core::ffi::c_void,
        _ => std::ptr::null_mut(),
    });
```
- `Window::window_handle() -> WindowHandle`（`$R\i-slint-core-1.19.1\api.rs:818-840`），非 Result；需 feature `raw-window-handle-06`（定义 `$R\slint-1.19.1\Cargo.toml.orig:97`；Cargo.toml 里加 `raw-window-handle = "0.6"` 依赖以使用 trait）
- **版本对应**：feature 名即版本 —— `raw-window-handle-06` ↔ raw-window-handle crate 0.6（slint 用 0.6.2）；HWND 在 `RawWindowHandle::Win32(Win32WindowHandle).hwnd`（NonZeroIsize）；Slint winit 后端的 `windows` crate 版本为 **0.62.2**（`$R\i-slint-backend-winit-1.19.1\Cargo.lock:5050-5051`），项目内要用 windows crate 转换时对齐 0.62：`windows::Win32::Foundation::HWND(hwnd_ptr)`
- 注意：窗口须已创建（show 后或事件循环转起来之后）才有句柄（api.rs:823-824 文档）

## 9. 渲染器选择与回退

**SLINT_BACKEND 取值**（`$R\slint-1.19.1\Cargo.toml.orig:166-176` 注释原文）：`Qt` / `winit` / `winit-femtovg` / `winit-skia` / `winit-software`；不可用时回退默认。解析函数 `parse_backend_env_var`（`$R\i-slint-backend-selector-1.19.1\lib.rs:183`）

**Rust 强制指定 + GPU 失败回退软件**：
```rust
slint::BackendSelector::new()
    .backend_name("winit".into())
    .renderer_name("femtovg".into())   // 或 "skia"
    .select()?;
```
- `BackendSelector`：`renderer_name()`（api.rs:248）、`backend_name()`（:258，会顺带解析 "winit-skia" 形式）、`select()`（:271）。定义文件 `$R\i-slint-backend-selector-1.19.1\api.rs`
- **回退机制**：选择器层面不静默回退（要求不满足直接报错，api.rs:320-344 只对 wgpu 前置检查）；**回退发生在 winit 后端建窗口时**——`try_create_window_with_fallback_renderer`（`$R\i-slint-backend-winit-1.19.1\lib.rs:178-210`）按 skia → femtovg-wgpu → femtovg → **software** → vello 顺序尝试，第一个成功者胜。默认 features（femtovg+software）下：GPU/OpenGL 建失败自动落到软件渲染。注意：落到软件渲染后透明失效（见项 7）——IconDock 若依赖圆角透明，需要检测或用 skia/femtovg-only 构建
- **skia 在 Windows 的图形 API**：默认 **Direct3D**（经 wgpu/DX12）：`direct3d_wgpu_surface_factory` 默认 `RequestedGraphicsAPI::Direct3D`（`$R\i-slint-renderer-skia-1.19.1\lib.rs:289-306`）；开了 `vulkan` feature 则优先 Vulkan（candidates 表 ：334-350）；`renderer-skia-opengl` 用 OpenGL；`renderer-skia-vulkan` 强制 Vulkan

## 10. 国际化（@tr / gettext / bundled translations）

- **@tr**：.slint 内 `Text { text: @tr("Settings"); }`，支持 `@tr("Hello {name}", name)` 与复数 `@tr("%n item(s)", n)`；默认上下文是组件名（slint-build lib.rs:240-246 说明）
- **两种翻译后端**：
  1. **gettext**：feature `gettext`（`$R\slint-1.19.1\Cargo.toml.orig:51`）+ 运行时宏 `slint::init_translations!(dir)`（slint lib.rs:419-421；示例 ：404、:415）。.po 放 `<dir>/<lang>/LC_MESSAGES/<crate>.po`
  2. **bundled translations**（无 gettext 依赖，编译期打进二进制）：build.rs 配置 + 运行时切换：
```rust
// build.rs
let config = slint_build::CompilerConfiguration::new()
    .with_bundled_translations("translations");   // 目录：translations/<lang>/LC_MESSAGES/<crate>.po
slint_build::compile_with_config("ui/app.slint", config).unwrap();
// main.rs（语言切换）
slint::select_bundled_translation("zh-CN")?;
```
- `with_bundled_translations`：`$R\slint-build-1.19.1\lib.rs:226-236`（格式与路径模式文档 ：218-224）；`compile_with_config` :427；`compile` :412
- `select_bundled_translation(language)`：`$R\i-slint-core-1.19.1\translations.rs:401-405`，slint re-export（slint lib.rs:246）；可用语言枚举 `available_languages()`（translations.rs:323-349）；切换后依赖该字符串的绑定自动重求值（translations.rs:375-380 依赖注册）
- 示例项目里 `@tr(...)` 在无翻译文件时按原文编译通过

## 11. 数据绑定：VecModel 与图标网格

**Rust（VecModel）**：
```rust
use slint::{ModelRc, VecModel};
use std::rc::Rc;
let model = Rc::new(VecModel::from(vec![IconEntry { name: "a".into(), icon: img }]));
panel.set_icons(ModelRc::from(model.clone()));
model.push(...);        // 行级增删改，UI 自动刷新（model_peer 通知）
model.set_vec_data(...);
```
- `VecModel<T>`：`$R\i-slint-core-1.19.1\model.rs:507`；`trait Model` :175（`row_count/row_data/set_row_data` + `ModelTracker`）；`ModelRc::new(VecModel::from(vec![...]))` 用法见 ：258-260 文档；模型变更 → Repeater 通知 → UI 刷新是自动的（model_peer.rs），无需手动刷新调用
- **.slint 侧**：`in property <[IconEntry]> icons;` + `for entry in root.icons: Rectangle { ... }`
- **GridView：不存在**。`$R\i-slint-compiler-1.19.1\widgets\`（全部风格）与编译器中搜 "gridview" 零匹配；std-widgets 只有 `ListView`（`widgets\common\listview.slint:7`，单列滚动列表）。**列数随宽度自适应**须自己实现两种方案之一：
  1. Rust 侧按面板宽度算列数，把扁平 Vec 切成 `VecModel<VecModel<IconEntry>>` 行模型，.slint 里双层 for：`for row in rows: HorizontalLayout { for e in row: IconCell {} }`；宽度变化（`changed width =>` 回调）时重建行模型
  2. 固定列数平铺 `for`（示例项目即此形态，编译通过）
- **自定义 struct**：**`#[slint::export]` 不存在**。i-slint-core-macros 只有 `SlintElement` derive、`identity`、`slint_doc` 三个过程宏（`$R\i-slint-core-macros-1.19.1\lib.rs:22、182、189`），slint 顶层未导出任何名为 export 的属性宏。正确方式：在 .slint 里 `export struct IconEntry { name: string, icon: image }`，编译器生成同名 Rust struct（`generate_struct`，`$R\i-slint-compiler-1.19.1\generator\rust.rs:839`；组件/struct 生成说明 slint lib.rs:118-124），Rust 侧直接构造该类型的值。**方向只能是 .slint 声明 → Rust 使用**，Rust 结构体不能反向导入
- struct 字段要求先声明后引用（示例编译时把 struct 移到使用之前才通过——编译器报 "Unknown type"）

## 12. 拖放（drag and drop）

**内部拖放（Slint 1.19 新增，可做"列表 → 网格"）**：
```slint
// 源：包住可拖元素
DragArea {
    data: root.drag-payload;        // in property <data-transfer>，opaque，须由 Rust 构造/读取
    drag-image: entry.icon;         // 拖动时跟随光标的位图
    allow-copy: true; allow-move: true; allow-link: true;
    dragging;                       // out bool
    drag-finished(action) => { /* action == DragAction.move 时删除源条目 */ }
}
// 目标
DropArea {
    has-drag; current-action;       // out，用于高亮
    can-drop(event) => { return event.proposed-action; }   // 返回 DragAction.none 拒绝
    dropped(event) => { /* 读 event.data；Rust 侧回调取 file_paths/plain_text/image */ 
                       return event.proposed-action; }
}
```
- 元素定义：`DragArea`（builtin_elements.rs:1883-1911 item，:1912-1934 element）、`DropArea`（:1936-1955 item，:1956-1969 element）
- `DropEvent` 字段：`data: DataTransfer`、`position: LogicalPosition`、`proposed_action: DragAction`（`$R\i-slint-common-1.19.1\builtin_structs.rs:116-133`，`#[non_exhaustive]`）；`DragAction` = `None/Copy/Move/Link`（`$R\i-slint-common-1.19.1\enums.rs:674-688`）；修饰键约定 Ctrl=copy、Shift=move、Ctrl+Shift=link（builtin_elements.rs:1923-1926 文档）
- `DataTransfer`（Rust）：`set_image/set_plain_text/set_file_paths/user_data`、`has_image/has_plain_text/has_file_paths/image/plain_text/file_paths`（`$R\i-slint-core-1.19.1\data_transfer.rs:73-356`）——**file_paths 是一等载荷**，可承载"图标文件路径列表"
- 运行时：同窗口内拖放完全在 core 处理（`$R\i-slint-core-1.19.1\input.rs:292-310 BackendDragEvent`、:1446-1491 DragData 状态机；DragArea 阈值启动 `InputEventResult::StartDrag`，items/drag_n_drop.rs:179-182）
- **跨应用/原生 OLE 拖放**：
  - **拖入（资源管理器 → 面板）**：Slint 的 `DropArea` **收不到**外部拖放——winit 后端没有任何把 OLE drop 转成 `BackendDragEvent`/`process_drag_event` 的代码（后端 grep `process_drag_event|BackendDragEvent|IDropTarget|DoDragDrop` 零匹配）。但 winit 0.30.13 自己有完整 OLE `IDropTarget` 实现（`$R\winit-0.30.13\src\platform_impl\windows\drop_handler.rs:140-146`），发 `WindowEvent::DroppedFile(PathBuf)/HoveredFile/HoveredFileCancelled`（winit event.rs:180-192）——**经 `on_winit_window_event`（项 6）接住，再用 `DataTransfer::set_file_paths` 转成载荷**，即可实现"从资源管理器拖文件进面板"
  - **拖出（面板 → 资源管理器）**：winit 后端未实现 OLE `DoDragDrop` 拖出源，未找到（结论：不支持）
- 无 feature 要求：DragArea/DropArea/data-transfer 默认 features 即可用（编译于示例项目验证）

## 13. 图片

```rust
let img = slint::Image::load_from_path(std::path::Path::new("icon.png"))?;   // 磁盘 PNG
let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w, h);
let img = slint::Image::from_rgba8(buf);            // 内存 RGBA（直色）
let img = slint::Image::from_rgba8_premultiplied(buf); // 预乘 RGBA
let img = slint::Image::from_rgb8(buf);
```
- API：`$R\i-slint-core-1.19.1\graphics\image.rs:1017（load_from_path）`、`:1026（from_rgb8）`、`:1035（from_rgba8）`、`:1047（from_rgba8_premultiplied）`、`:1062（from_rgb565，feature）`
- 格式支持：默认仅 PNG + JPEG；feature `image-default-formats` 解锁 ICO/BMP/WebP/TIFF/GIF 等（`$R\slint-1.19.1\Cargo.toml.orig:100-104` 文档）。**IconDock 读桌面图标缓存若是 .ico/.bmp 文件需开这个 feature**
- PNG 缓存 → 图标的方式：`HashMap<PathBuf, Image>` 常驻缓存即可；`Image` 是引用计数的 `SharedVector` 像素，clone 廉价；`Image::size()` 取像素尺寸（image.rs:1325）
- .slint 侧：`@image-url("icon.png")`（相对 .slint 文件编译期嵌入）或 `source: entry.icon`（模型喂）

## 14. 字体

- **设微软雅黑**：`default-font-family: "Microsoft YaHei UI";`（Window 根属性；builtin_elements.rs:2279；Text 级 `font-family` :1140）
- **不需要内嵌字体**：文本栈用 fontique 枚举**系统字体**（`$R\i-slint-core-1.19.1\font_collection.rs:36` `system_collection(true)`），Windows 上 DirectWrite 全量枚举，雅黑/宋体/Segoe 直接可用
- **中英文混排**：fontique 自带 per-script fallback（中文缺字自动回退其它字体）。需要精细控制回退链时可用 unstable API：`slint::fontique_012::shared_collection()` + `register_fonts` + `append_fallbacks`（`$R\slint-1.19.1\lib.rs:755-793`，feature `unstable-fontique-012`，:315）
- 内嵌字体的两种方式（可选）：a) .slint 里 `import "appfont.ttf";`——编译器把 .ttf/.ttc/.otf 当字体资源嵌入（`$R\i-slint-compiler-1.19.1\fileaccess.rs:8-10`，object_tree.rs:53 embedded fonts）；b) 运行时 fontique 注册（上条）
- 结论：IconDock 用 `default-font-family: "Microsoft YaHei UI"` 即可，无需内嵌；只有要钉死版本字体时才内嵌

## 15. PopupWindow（跟随鼠标）

```slint
property <length> popup-x;
property <length> popup-y;
popup := PopupWindow {
    x: root.popup-x; y: root.popup-y;     // 定位须内绑外属性
    close-policy: PopupClosePolicy.close-on-click-outside;
    Rectangle { /* 内容 */ }
}
TouchArea {
    moved => { root.popup-x = self.mouse-x + 12px; root.popup-y = self.mouse-y + 12px; }
    clicked => { popup.show(); }
}
```
- 定义：builtin_elements.rs:3493-3577（element）;属性 `width/height/close-policy/is-open`，函数 `show()/close()`（:3550-3557）。`PopupClosePolicy`：默认任何点击关闭；`close-on-click-outside`；`no-auto-close`（须手动 close()）
- **坑（已在示例中踩过并修正）**：PopupWindow 内部属性（含 x/y）不能从外部组件赋值（编译错误 "Cannot access property ... inside of a PopupWindow from enclosing component"，slint#4438，builtin_elements.rs:3513 文档注明）——跟随鼠标必须走"根属性 + 内部绑定"方向
- 坐标是父元素（窗口）内逻辑坐标

## 16. 全局热键与单实例：Slint 不提供

- **全局热键：未找到**。对 slint / i-slint-core / i-slint-backend-winit / i-slint-backend-selector 全文搜索 `RegisterHotKey|global.shortcut|hotkey` 零匹配。Slint 的 `shortcut` 只有窗口内焦点语义（MenuItem shortcut 还注明托盘菜单里被忽略，builtin_elements.rs:4326-4328）。IconDock 需自行用 windows crate `RegisterHotKeyW` + 接进事件循环，或独立线程消息窗口
- **单实例：未找到**。搜索 `single.instance|singleinstance|instance.lock|named mutex|CreateMutex` 零匹配。需自行实现（如 `CreateMutexW` 命名互斥体）

---

## 附：示例项目编译证据

- 项目：`C:\Users\<user>\AppData\Local\Temp\icondock-spike\w1-slint-api\probe\`
  - `ui\app.slint`：no-frame+transparent+圆角窗口、always-on-top、resize-border-width、WindowMoveArea、ContextMenuArea(Menu/MenuItem/MenuSeparator)、DragArea+DropArea(data-transfer/DropEvent/DragAction)、PopupWindow(close-policy/内绑外属性)、@tr、default-font-family、SystemTrayIcon(顶级组件)、export struct IconEntry、for+VecModel 网格
  - `src\main.rs`：BackendSelector(backend_name/renderer_name/select)、PanelWindow::new、VecModel+ModelRc+set_icons、Image::load_from_path、Image::from_rgba8、on_winit_window_event(WindowEvent::Focused)、window_handle()→RawWindowHandle::Win32→HWND、set_position(Logical)、set_size(Logical)、scale_factor/position/size、DockTray::new+on_quit、hide、run_event_loop
  - `build.rs`：slint_build::compile
  - Cargo.toml：`slint = { version = "=1.19.1", features = ["raw-window-handle-06", "unstable-winit-030"] }` + `raw-window-handle = "0.6"`
- 最终编译：`Finished `dev` profile ... in 3.24s`，无 error 无 warning（probe\build.log 尾部）
- 编译过程中踩到并修正的坑（对后续实现有用）：
  1. `.slint` 中 `export struct` 必须先声明后引用，否则 "Unknown type"
  2. Rectangle 圆角属性是 `border-radius`，没有 `radius`
  3. PopupWindow 内部属性不可从外部赋值（#4438），定位走根属性内绑
  4. `Window::window_handle()` 返回 `WindowHandle` 而非 Result；取 RawWindowHandle 用 `HasWindowHandle::window_handle()`（0.6 推荐 trait，旧的 `HasRawWindowHandle` 已 deprecated），且返回 `Result<RawWindowHandle, HandleError>`
  5. `quit_event_loop()` 返回 `Option<()>`（旧 API `Result` 的兼容形态），闭包里需 `;`
  6. 回调闭包借用组件自身须用 `as_weak()` + `move`

## 明确"未找到/未支持"清单

| 能力 | 结论 | 依据 |
| --- | --- | --- |
| SystemTrayIcon 右键单击回调 | 无独立回调，右键固定弹 Menu | builtin_elements.rs:4252-4256、system_tray/windows.rs:269 |
| GridView 组件 | 不存在，网格需手写 | widgets/ 全目录与编译器 "gridview" 零匹配 |
| #[slint::export]（Rust struct 导入 .slint） | 不存在，方向只能 .slint→Rust | i-slint-core-macros\lib.rs 仅 3 个宏 |
| DropArea 接收外部（OLE）拖入 | winit 后端未接，需绕道 on_winit_window_event + DroppedFile | winit 后端 grep process_drag_event/IDropTarget 零匹配 |
| 面板拖出（OLE DoDragDrop 拖出源） | 不支持 | 同上零匹配 |
| 软件渲染器下的窗口透明 | 不支持（alpha 恒 0xff，presentation_may_use_transparency=false） | renderer/sw.rs:139-146、lib.rs:89-91 |
| 全局热键 | Slint 不提供 | RegisterHotKey/hotkey 全局零匹配 |
| 单实例机制 | Slint 不提供 | CreateMutex/single instance 零匹配 |
| Windows 上 muda MenuBar + 透明共存 | 不支持（带 MenuBar 强制不透明）；ContextMenuArea 不受影响 | winitwindowadapter.rs:748-752 |
