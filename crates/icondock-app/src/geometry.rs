//! 面板位置与尺寸的换算与记忆。全部是纯函数，不碰窗口，方便单元测试。
//!
//! 记忆方式是"所在显示器加相对坐标"（方案 4.1）：锚定显示器物理矩形，
//! 记面板左上角相对显示器宽高的比例。显示器移除或分辨率变化导致面板放不下时回到居中。

use std::path::{Path, PathBuf};

use icondock_core::platform::{Monitor, Point, Rect};

/// 首次显示的默认逻辑尺寸（方案 4.1：居中 720×520）
pub const DEFAULT_LOGICAL_SIZE: LogicalSize = LogicalSize::new(720.0, 520.0);
/// 可拖动缩放的最小逻辑尺寸（方案 4.1：480×360）
pub const MIN_LOGICAL_SIZE: LogicalSize = LogicalSize::new(480.0, 360.0);

/// 面板的逻辑尺寸。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalSize {
    pub width: f64,
    pub height: f64,
}

impl LogicalSize {
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

/// 一份面板几何记忆。
#[derive(Debug, Clone, PartialEq)]
pub struct PanelGeometry {
    /// 记忆锚定的显示器物理矩形。对不上号（换了显示器或改了分辨率布局）时整条作废。
    pub monitor_bounds: Rect,
    /// 面板左上角相对显示器宽高的比例，0.0 到 1.0。
    pub rel_x: f64,
    pub rel_y: f64,
    /// 面板逻辑尺寸。
    pub width: f64,
    pub height: f64,
}

/// 把逻辑尺寸压到不小于最小尺寸；非法值（NaN 等）回退到默认尺寸。
pub fn clamp_logical_size(size: LogicalSize) -> LogicalSize {
    let width = if size.width.is_finite() {
        size.width.max(MIN_LOGICAL_SIZE.width)
    } else {
        DEFAULT_LOGICAL_SIZE.width
    };
    let height = if size.height.is_finite() {
        size.height.max(MIN_LOGICAL_SIZE.height)
    } else {
        DEFAULT_LOGICAL_SIZE.height
    };
    LogicalSize { width, height }
}

/// 计算面板在该显示器上的左上角物理位置：有可用的记忆就用记忆，否则居中。
pub fn placement(
    monitor: &Monitor,
    remembered: Option<&PanelGeometry>,
    logical: LogicalSize,
) -> Point {
    let scale = effective_scale(monitor.scale_factor);
    let size = clamp_logical_size(logical);
    let phys_w = physical_pixels(size.width, scale) as i32;
    let phys_h = physical_pixels(size.height, scale) as i32;

    if let Some(geometry) = remembered {
        if geometry.monitor_bounds == monitor.bounds
            && (0.0..=1.0).contains(&geometry.rel_x)
            && (0.0..=1.0).contains(&geometry.rel_y)
        {
            let x =
                monitor.bounds.x + (geometry.rel_x * monitor.bounds.width as f64).round() as i32;
            let y =
                monitor.bounds.y + (geometry.rel_y * monitor.bounds.height as f64).round() as i32;
            let panel = Rect {
                x,
                y,
                width: phys_w,
                height: phys_h,
            };
            if fits_in(&panel, &monitor.bounds) {
                return Point { x, y };
            }
        }
    }

    // 居中。面板比屏幕还大时（极端的分辨率变化）贴着显示器左上角
    Point {
        x: monitor.bounds.x + (monitor.bounds.width - phys_w).max(0) / 2,
        y: monitor.bounds.y + (monitor.bounds.height - phys_h).max(0) / 2,
    }
}

/// 从当前的物理位置与尺寸反推一份记忆。`scale` 是面板窗口当时的缩放系数。
pub fn remember(monitor: &Monitor, position: Point, size: (i32, i32), scale: f64) -> PanelGeometry {
    let scale = effective_scale(scale);
    let rel_x = if monitor.bounds.width > 0 {
        ((position.x - monitor.bounds.x) as f64 / monitor.bounds.width as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let rel_y = if monitor.bounds.height > 0 {
        ((position.y - monitor.bounds.y) as f64 / monitor.bounds.height as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    PanelGeometry {
        monitor_bounds: monitor.bounds,
        rel_x,
        rel_y,
        width: (size.0 as f64 / scale).max(MIN_LOGICAL_SIZE.width),
        height: (size.1 as f64 / scale).max(MIN_LOGICAL_SIZE.height),
    }
}

/// 找覆盖 `point` 的显示器；鼠标位置拿不到或在所有显示器之外时回主屏。
pub fn monitor_for_point(monitors: &[Monitor], point: Option<Point>) -> Option<&Monitor> {
    if monitors.is_empty() {
        return None;
    }
    let Some(point) = point else {
        return monitors.iter().find(|monitor| monitor.is_primary);
    };
    if let Some(hit) = monitors
        .iter()
        .find(|monitor| rect_contains(&monitor.bounds, point))
    {
        return Some(hit);
    }
    monitors.iter().find(|monitor| monitor.is_primary)
}

/// 显示器/窗口的缩放系数兜底：非法值按 100% 处理。
pub(crate) fn effective_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// 逻辑尺寸乘缩放，四舍五入成物理像素。落位（[`placement`]）与
/// `panel::show` 下发窗口尺寸共用这一条换算，两边不会差出一个 round。
pub(crate) fn physical_pixels(logical: f64, scale: f64) -> f64 {
    (logical * scale).round()
}

/// `inner` 是否完整落在 `bounds` 里（允许贴边）。
fn fits_in(inner: &Rect, bounds: &Rect) -> bool {
    inner.x >= bounds.x
        && inner.y >= bounds.y
        && inner.x + inner.width <= bounds.x + bounds.width
        && inner.y + inner.height <= bounds.y + bounds.height
}

fn rect_contains(rect: &Rect, point: Point) -> bool {
    point.x >= rect.x
        && point.x < rect.x + rect.width
        && point.y >= rect.y
        && point.y < rect.y + rect.height
}

/// 几何记忆的存取抽象。集成时若决定并入 `settings.json`，换一个实现即可。
pub trait GeometryStore {
    /// 没有记忆或记忆损坏时返回 `None`。
    fn load(&self) -> Option<PanelGeometry>;
    fn save(&self, geometry: &PanelGeometry);
}

/// 写到 `<config>/panel-geometry.json` 的实现。
///
/// 这里是有意的手写编解码：容错语义要精确控制（缺字段、坏数字一律当作没有记忆，
/// 方案 4.12 的"解析失败恢复默认"），格式也只有自产自销这一家。换 serde_json
/// 试过一轮：等价对齐后行数反而更多、容错比手写更严（见 slice-5 报告的任务 4），所以不换。
#[derive(Debug, Clone)]
pub struct JsonGeometryStore {
    path: PathBuf,
}

impl JsonGeometryStore {
    pub fn new(config_dir: &Path) -> Self {
        Self {
            path: config_dir.join("panel-geometry.json"),
        }
    }

    /// 测试用：指定文件路径。
    #[cfg(test)]
    fn with_path(path: PathBuf) -> Self {
        Self { path }
    }
}

impl GeometryStore for JsonGeometryStore {
    fn load(&self) -> Option<PanelGeometry> {
        let text = std::fs::read_to_string(&self.path).ok()?;
        decode(&text)
    }

    fn save(&self, geometry: &PanelGeometry) {
        // 先写临时文件再改名（方案 4.12）：写一半断电不会损坏正式文件
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = self.path.with_extension("json.tmp");
        if std::fs::write(&tmp, encode(geometry)).is_ok() {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }
}

fn encode(geometry: &PanelGeometry) -> String {
    format!(
        "{{\"version\":1,\"monitor_x\":{},\"monitor_y\":{},\"monitor_w\":{},\"monitor_h\":{},\
         \"rel_x\":{},\"rel_y\":{},\"width\":{},\"height\":{}}}",
        geometry.monitor_bounds.x,
        geometry.monitor_bounds.y,
        geometry.monitor_bounds.width,
        geometry.monitor_bounds.height,
        geometry.rel_x,
        geometry.rel_y,
        geometry.width,
        geometry.height,
    )
}

/// 从自产格式里取出一个数字字段的值。找不到或不是合法数字时返回 `None`。
fn extract_number(text: &str, key: &str) -> Option<f64> {
    let needle = format!("\"{key}\":");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && !matches!(c, '-' | '+' | '.' | 'e' | 'E'))
        .unwrap_or(rest.len());
    rest[..end]
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

fn decode(text: &str) -> Option<PanelGeometry> {
    let i32_of = |v: f64| v.round() as i32;
    let monitor_x = i32_of(extract_number(text, "monitor_x")?);
    let monitor_y = i32_of(extract_number(text, "monitor_y")?);
    let monitor_w = i32_of(extract_number(text, "monitor_w")?);
    let monitor_h = i32_of(extract_number(text, "monitor_h")?);
    let rel_x = extract_number(text, "rel_x")?;
    let rel_y = extract_number(text, "rel_y")?;
    let width = extract_number(text, "width")?;
    let height = extract_number(text, "height")?;

    if monitor_w <= 0 || monitor_h <= 0 {
        return None;
    }
    if !(0.0..=1.0).contains(&rel_x) || !(0.0..=1.0).contains(&rel_y) {
        return None;
    }
    let size = clamp_logical_size(LogicalSize::new(width, height));
    Some(PanelGeometry {
        monitor_bounds: Rect {
            x: monitor_x,
            y: monitor_y,
            width: monitor_w,
            height: monitor_h,
        },
        rel_x,
        rel_y,
        width: size.width,
        height: size.height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(x: i32, y: i32, width: i32, height: i32, scale: f64, primary: bool) -> Monitor {
        Monitor {
            bounds: Rect {
                x,
                y,
                width,
                height,
            },
            scale_factor: scale,
            is_primary: primary,
        }
    }

    fn primary_1080p() -> Monitor {
        monitor(0, 0, 1920, 1080, 1.0, true)
    }

    #[test]
    fn clamp_lifts_sizes_below_the_minimum() {
        assert_eq!(
            clamp_logical_size(LogicalSize::new(100.0, 200.0)),
            MIN_LOGICAL_SIZE
        );
        assert_eq!(
            clamp_logical_size(LogicalSize::new(800.0, 600.0)),
            LogicalSize::new(800.0, 600.0)
        );
    }

    #[test]
    fn clamp_recovers_from_invalid_sizes() {
        assert_eq!(
            clamp_logical_size(LogicalSize::new(f64::NAN, f64::NEG_INFINITY)),
            DEFAULT_LOGICAL_SIZE
        );
    }

    #[test]
    fn effective_scale_falls_back_to_one_on_invalid_values() {
        // 正常值原样返回，零、负数、NaN、正负无穷一律按 100% 处理。
        // panel_shown 的窗口缩放读数也走这条兜底（f32 转 f64 后判断，结果一致）
        assert_eq!(effective_scale(1.5), 1.5);
        assert_eq!(effective_scale(0.0), 1.0);
        assert_eq!(effective_scale(-1.25), 1.0);
        assert_eq!(effective_scale(f64::NAN), 1.0);
        assert_eq!(effective_scale(f64::INFINITY), 1.0);
        assert_eq!(effective_scale(f64::NEG_INFINITY), 1.0);
    }

    #[test]
    fn first_placement_centers_on_the_monitor() {
        let position = placement(&primary_1080p(), None, DEFAULT_LOGICAL_SIZE);
        // (1920-720)/2 = 600，(1080-520)/2 = 280
        assert_eq!(position, Point { x: 600, y: 280 });
    }

    #[test]
    fn remembered_position_is_used_when_it_fits() {
        let bounds = primary_1080p().bounds;
        let memory = PanelGeometry {
            monitor_bounds: bounds,
            rel_x: 0.25,
            rel_y: 0.2,
            width: 720.0,
            height: 520.0,
        };
        let position = placement(
            &primary_1080p(),
            Some(&memory),
            LogicalSize::new(720.0, 520.0),
        );
        assert_eq!(position, Point { x: 480, y: 216 });
    }

    #[test]
    fn remembered_position_on_a_different_monitor_layout_is_discarded() {
        // 记忆锚定在 1920x1080，现在显示器变成了 2560x1440：整条作废，回居中
        let memory = PanelGeometry {
            monitor_bounds: Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            rel_x: 0.9,
            rel_y: 0.9,
            width: 720.0,
            height: 520.0,
        };
        let wide = monitor(0, 0, 2560, 1440, 1.0, true);
        let position = placement(&wide, Some(&memory), DEFAULT_LOGICAL_SIZE);
        assert_eq!(
            position,
            Point {
                x: (2560 - 720) / 2,
                y: (1440 - 520) / 2
            }
        );
    }

    #[test]
    fn out_of_bounds_memory_falls_back_to_center() {
        // rel_x=0.9 把面板左上角放到 1728，720 宽的面板会伸出 1920 宽的屏幕右边
        let memory = PanelGeometry {
            monitor_bounds: primary_1080p().bounds,
            rel_x: 0.9,
            rel_y: 0.1,
            width: 720.0,
            height: 520.0,
        };
        let position = placement(&primary_1080p(), Some(&memory), DEFAULT_LOGICAL_SIZE);
        assert_eq!(position, Point { x: 600, y: 280 });
    }

    #[test]
    fn secondary_monitor_on_the_left_uses_negative_coordinates() {
        // 副屏在主屏左边：x 从 -1920 开始
        let left = monitor(-1920, 0, 1920, 1080, 1.0, false);
        let position = placement(&left, None, DEFAULT_LOGICAL_SIZE);
        assert_eq!(
            position,
            Point {
                x: -1920 + 600,
                y: 280
            }
        );
        assert!(position.x < 0);
    }

    #[test]
    fn scale_factor_150_percent_scales_the_physical_size() {
        let scaled = monitor(0, 0, 2880, 1620, 1.5, true);
        let position = placement(&scaled, None, DEFAULT_LOGICAL_SIZE);
        // 物理尺寸 720*1.5=1080，(2880-1080)/2 = 900；(1620-780)/2 = 420
        assert_eq!(position, Point { x: 900, y: 420 });
    }

    #[test]
    fn remember_round_trips_through_placement() {
        let mon = primary_1080p();
        let dragged = Point { x: 300, y: 90 };
        let memory = remember(&mon, dragged, (1440, 900), 2.0);
        // 物理尺寸 1440x900 在 2.0 缩放下是 720x450 逻辑，不小于最小值
        assert_eq!(memory.width, 720.0);
        assert_eq!(memory.height, 450.0);
        assert_eq!(memory.monitor_bounds, mon.bounds);
        // 放回去应该回到拖动后的位置
        let position = placement(
            &mon,
            Some(&memory),
            LogicalSize::new(memory.width, memory.height),
        );
        assert_eq!(position, dragged);
    }

    #[test]
    fn remember_clamps_positions_outside_the_monitor() {
        let mon = primary_1080p();
        let memory = remember(&mon, Point { x: -50, y: 2000 }, (720, 520), 1.0);
        assert_eq!(memory.rel_x, 0.0);
        assert_eq!(memory.rel_y, 1.0);
    }

    #[test]
    fn monitor_for_point_hits_the_right_monitor_and_falls_back_to_primary() {
        let left = monitor(-1920, 0, 1920, 1080, 1.0, false);
        let right = monitor(0, 0, 1920, 1080, 1.0, true);
        let monitors = [left, right];

        // 副屏内的点
        assert_eq!(
            monitor_for_point(&monitors, Some(Point { x: -1000, y: 500 })).map(|m| m.bounds),
            Some(left.bounds)
        );
        // 屏幕缝隙（所有显示器之外）回主屏
        assert_eq!(
            monitor_for_point(&monitors, Some(Point { x: 5000, y: 500 })).map(|m| m.bounds),
            Some(right.bounds)
        );
        // 鼠标位置拿不到也回主屏
        assert_eq!(
            monitor_for_point(&monitors, None).map(|m| m.bounds),
            Some(right.bounds)
        );
        // 没有任何显示器时返回 None
        assert!(monitor_for_point(&[], None).is_none());
    }

    /// 旧手写实现的典型产物（format! 写整数不带小数点）必须读出同样的值
    #[test]
    fn legacy_format_sample_still_decodes_the_same() {
        let text = r#"{"version":1,"monitor_x":0,"monitor_y":0,"monitor_w":1920,"monitor_h":1080,"rel_x":0.25,"rel_y":0.125,"width":720,"height":520}"#;
        let decoded = decode(text).expect("旧格式样本必须可读");
        assert_eq!(
            decoded.monitor_bounds,
            Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080
            }
        );
        assert_eq!(decoded.rel_x, 0.25);
        assert_eq!(decoded.rel_y, 0.125);
        assert_eq!(decoded.width, 720.0);
        assert_eq!(decoded.height, 520.0);
    }

    #[test]
    fn geometry_json_round_trips() {
        let memory = PanelGeometry {
            monitor_bounds: Rect {
                x: -1920,
                y: 0,
                width: 1920,
                height: 1080,
            },
            rel_x: 0.25,
            rel_y: 0.125,
            width: 720.0,
            height: 520.0,
        };
        let decoded = decode(&encode(&memory)).expect("自产格式必须能解析");
        assert_eq!(decoded, memory);
    }

    #[test]
    fn corrupted_geometry_files_decode_to_none() {
        assert!(decode("").is_none());
        assert!(decode("不是 JSON").is_none());
        assert!(
            decode("{\"version\":1,\"monitor_x\":0}").is_none(),
            "缺字段当作没有记忆"
        );
        assert!(
            decode(
                "{\"version\":1,\"monitor_x\":0,\"monitor_y\":0,\"monitor_w\":0,\"monitor_h\":1080,\
                 \"rel_x\":0.5,\"rel_y\":0.5,\"width\":720,\"height\":520}"
            )
            .is_none(),
            "显示器宽为 0 的记录无效"
        );
        assert!(
            decode(
                "{\"version\":1,\"monitor_x\":0,\"monitor_y\":0,\"monitor_w\":1920,\"monitor_h\":1080,\
                 \"rel_x\":5.0,\"rel_y\":0.5,\"width\":720,\"height\":520}"
            )
            .is_none(),
            "比例越界的记录无效"
        );
    }

    #[test]
    fn store_saves_and_loads_across_instances() {
        // temp_dir 在部分环境不可写，用带探测回退的测试目录
        let dir = crate::crash::test_support::writable_test_dir("geometry");
        let path = dir.join("panel-geometry.json");
        let _ = std::fs::remove_dir_all(&dir);
        let store = JsonGeometryStore::with_path(path.clone());
        assert!(store.load().is_none(), "没有文件时当作没有记忆");

        let memory = PanelGeometry {
            monitor_bounds: Rect {
                x: 0,
                y: 0,
                width: 3840,
                height: 2160,
            },
            rel_x: 0.5,
            rel_y: 0.5,
            width: 960.0,
            height: 700.0,
        };
        store.save(&memory);
        // 另起一个实例（新对象）读同一份文件
        let reopened = JsonGeometryStore::with_path(path.clone());
        assert_eq!(reopened.load().as_ref(), Some(&memory));

        // 写坏文件后当作没有记忆，而不是报错
        std::fs::write(&path, "{{{{").unwrap();
        assert!(reopened.load().is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
