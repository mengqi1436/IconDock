//! 图标提取：用 `IShellItemImageFactory` 取目标图标并转成 RGBA。
//!
//! 尺寸策略与 HBITMAP 读取方式来自 W3 探针的 `extract_icon`（实测可行）：
//! 按固定尺寸阶梯请求（`SIIGBF_BIGGERSIZEOK` 保证结果不小于请求值），取到后用
//! `GetDIBits` 读 32 位像素，再缩放到请求的边长。

use core::ffi::c_void;

use windows::core::HSTRING;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, DIB_RGB_COLORS,
};
use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName};

use crate::com;
use crate::scan::{icon_flags, shell_item_path};
use icondock_core::model::{SystemTool, Target};
use icondock_core::platform::{PlatformError, PlatformResult, RgbaIcon};

/// 原生支持的尺寸阶梯，从小到大。与 W3 探针一致（256、192、128、96、64、48、32）。
const LADDER: [u32; 7] = [32, 48, 64, 96, 128, 192, 256];

/// 取目标的图标。`size` 是物理像素边长，结果是正好 `size × size` 的 RGBA8。
pub(crate) fn icon(target: &Target, size: u32) -> PlatformResult<Option<RgbaIcon>> {
    let path = match target {
        // 快捷方式、文件、文件夹、商店应用都按 shell 项取图
        Target::Lnk { .. } | Target::File { .. } | Target::Folder { .. } | Target::Appx { .. } => {
            shell_item_path(target).unwrap_or_default()
        }
        // 网址要抓 favicon，不在本里程碑
        Target::Url { .. } => return Ok(None),
        // 系统工具用 shell 解析名（CLSID / ms-settings:）取图，取不到交给调用方用默认图标
        Target::System { tool } => match system_tool_parsing_name(*tool) {
            Some(name) => name.to_owned(),
            None => return Ok(None),
        },
    };
    if size == 0 {
        return Err(PlatformError::Unsupported("图标边长必须大于 0".to_owned()));
    }
    com::with_com(|| extract_rgba(&path, size))
}

/// 系统工具的 shell 解析名。动作类工具（锁定、睡眠等）没有可取图的对象，返回 `None`。
/// CLSID 来自方案 4.6 的表；清空回收站复用回收站对象的图标。
fn system_tool_parsing_name(tool: SystemTool) -> Option<&'static str> {
    match tool {
        SystemTool::ThisPc => Some("shell:::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"),
        SystemTool::RecycleBin | SystemTool::EmptyRecycleBin => {
            Some("shell:::{645FF040-5081-101B-9F08-00AA002F954E}")
        }
        SystemTool::Settings => Some("ms-settings:"),
        SystemTool::Run => Some("shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}"),
        SystemTool::ShowDesktop => Some("shell:::{3080F90D-D7AD-11D9-BD98-0000947B0257}"),
        SystemTool::NetworkConnections => Some("shell:::{992CFFA0-F557-101A-88EC-00DD010CCC48}"),
        SystemTool::ControlPanel => Some("C:\\Windows\\System32\\control.exe"),
        SystemTool::TaskManager => Some("C:\\Windows\\System32\\taskmgr.exe"),
        // 动作类工具没有对应的 shell 对象
        SystemTool::Lock
        | SystemTool::Sleep
        | SystemTool::Shutdown
        | SystemTool::Reboot
        | SystemTool::Logoff
        | SystemTool::Hibernate => None,
    }
}

/// 图标请求尺寸的尝试顺序：从「不小于请求值的最接近阶梯尺寸」起向上取完阶梯，
/// 阶梯里没有请求值时把请求值追到最后（直接请求原值）。
fn ladder_sizes(size: u32) -> Vec<u32> {
    let from_ladder = LADDER.iter().copied().find(|&s| s >= size);
    let mut sizes: Vec<u32> = match from_ladder {
        Some(s) => LADDER.iter().copied().filter(|&s2| s2 >= s).collect(),
        None => vec![size],
    };
    if !sizes.contains(&size) {
        sizes.push(size);
    }
    sizes
}

/// BGRA -> RGBA；shell 图标常常不带 alpha，全 0 时强制不透明（W3 实测行为）。
/// as_chunks 把字节按 4 个一组切成 [u8; 4]，避免手写下标。
fn bgra_to_rgba(pixels: &mut [u8]) {
    let all_zero_alpha = pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0);
    for p in pixels.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        if all_zero_alpha {
            p[3] = 255;
        }
    }
}

/// 按 shell 项路径取图标并转成正好 `size × size` 的 RGBA8。取不到返回 `Ok(None)`。
fn extract_rgba(item_path: &str, size: u32) -> PlatformResult<Option<RgbaIcon>> {
    // 安全性：全程只写本地缓冲；HBITMAP 在所有出口都 DeleteObject
    unsafe {
        // 商店应用的裸解析名（包族名!应用ID）桌面解析器定位不到，需要挂
        // shell:AppsFolder\ 前缀（W3 实测）；普通路径第一步就成功
        let mut factory: Option<IShellItemImageFactory> = None;
        for candidate in [
            item_path.to_string(),
            format!("shell:AppsFolder\\{item_path}"),
        ] {
            match SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(
                &HSTRING::from(&candidate),
                None::<&windows::Win32::System::Com::IBindCtx>,
            ) {
                Ok(f) => {
                    factory = Some(f);
                    break;
                }
                Err(_) => continue,
            }
        }
        let Some(factory) = factory else {
            return Ok(None);
        };

        // 从"不小于 size 的最接近阶梯尺寸"开始向上请求，都失败时直接请求 size
        let sizes = ladder_sizes(size);

        let mut hbmp = None;
        for &s in &sizes {
            if let Ok(h) = factory.GetImage(
                windows::Win32::Foundation::SIZE {
                    cx: s as i32,
                    cy: s as i32,
                },
                icon_flags(),
            ) {
                hbmp = Some(h);
                break;
            }
        }
        let Some(hbmp) = hbmp else {
            return Ok(None);
        };

        // HBITMAP 元信息：优先 GetObjectW，失败用 GetDIBits 探测
        let mut bm = BITMAP::default();
        let got = GetObjectW(
            hbmp.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut c_void),
        );
        let (w, h) = if got != 0 {
            (bm.bmWidth.unsigned_abs(), bm.bmHeight.unsigned_abs())
        } else {
            let mut probe = bmi32(0, 0);
            let hdc = CreateCompatibleDC(None);
            let ok = GetDIBits(hdc, hbmp, 0, 0, None, &mut probe, DIB_RGB_COLORS);
            let _ = DeleteDC(hdc);
            if ok == 0 {
                let _ = DeleteObject(hbmp.into());
                return Ok(None);
            }
            (
                probe.bmiHeader.biWidth.unsigned_abs(),
                probe.bmiHeader.biHeight.unsigned_abs(),
            )
        };
        if w == 0 || h == 0 {
            let _ = DeleteObject(hbmp.into());
            return Ok(None);
        }

        // biHeight 用负值表示自顶向下（top-down），拿到 BGRA
        let mut bmi = bmi32(w as i32, -(h as i32));
        let mut pixels = vec![0u8; w as usize * h as usize * 4];
        let hdc = CreateCompatibleDC(None);
        let lines = GetDIBits(
            hdc,
            hbmp,
            0,
            h,
            Some(pixels.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(hdc);
        let _ = DeleteObject(hbmp.into());
        if lines == 0 {
            return Ok(None);
        }

        // BGRA -> RGBA；shell 图标常常不带 alpha，全 0 时强制不透明（W3 实测行为）
        bgra_to_rgba(&mut pixels);

        // 请求尺寸与实际尺寸不一致时缩放到正好 size × size
        let result = if w == size && h == size {
            RgbaIcon::new(size, size, pixels)
        } else {
            RgbaIcon::new(size, size, resize_box(&pixels, w, h, size, size))
        };
        Ok(Some(result))
    }
}

/// 构造一个 32 位 BGRA 的 `BITMAPINFO`。`h` 为负表示自顶向下行序。
fn bmi32(w: i32, h: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: h,
            biPlanes: 1,
            biBitCount: 32,
            // BI_RGB = 0
            biCompression: 0,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// 盒式滤波缩放 RGBA8 像素，支持放大与缩小。
///
/// 对每个目标像素，计算它在源图里覆盖的矩形区域并对该区域求平均。缩小是标准盒式
/// 滤波；放大时区域通常落在单个源像素内，效果接近最近邻。alpha 不预乘直接平均，
/// 边缘会有轻微混色，对图标缩放足够（任务要求"质量过得去即可"）。
pub(crate) fn resize_box(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    assert_eq!(
        src.len(),
        sw as usize * sh as usize * 4,
        "源像素长度与尺寸不符"
    );
    let mut dst = vec![0u8; dw as usize * dh as usize * 4];
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return dst;
    }
    let sx_ratio = sw as f64 / dw as f64;
    let sy_ratio = sh as f64 / dh as f64;
    for dy in 0..dh {
        // 目标第 dy 行覆盖源图 [sy0, sy1) 区间
        let fy0 = dy as f64 * sy_ratio;
        let fy1 = (dy + 1) as f64 * sy_ratio;
        let sy0 = fy0.floor() as u32;
        let sy1 = (fy1.ceil() as u32).clamp(sy0 + 1, sh);
        for dx in 0..dw {
            let fx0 = dx as f64 * sx_ratio;
            let fx1 = (dx + 1) as f64 * sx_ratio;
            let sx0 = fx0.floor() as u32;
            let sx1 = (fx1.ceil() as u32).clamp(sx0 + 1, sw);
            // 对覆盖区域求平均
            let mut sum = [0u64; 4];
            let n = (sx1 - sx0) as u64 * (sy1 - sy0) as u64;
            for y in sy0..sy1 {
                let row = y as usize * sw as usize;
                for x in sx0..sx1 {
                    let p = (row + x as usize) * 4;
                    sum[0] += src[p] as u64;
                    sum[1] += src[p + 1] as u64;
                    sum[2] += src[p + 2] as u64;
                    sum[3] += src[p + 3] as u64;
                }
            }
            let d = (dy as usize * dw as usize + dx as usize) * 4;
            dst[d] = (sum[0] / n) as u8;
            dst[d + 1] = (sum[1] / n) as u8;
            dst[d + 2] = (sum[2] / n) as u8;
            dst[d + 3] = (sum[3] / n) as u8;
        }
    }
    dst
}

#[cfg(test)]
mod tests {
    use super::{bgra_to_rgba, ladder_sizes, resize_box};

    /// 生成 1×1 测试像素。
    fn px(r: u8, g: u8, b: u8, a: u8) -> Vec<u8> {
        vec![r, g, b, a]
    }

    #[test]
    fn ladder_sizes_starts_at_nearest_ladder_step() {
        // 请求值恰在阶梯：从该级起向上全取
        assert_eq!(ladder_sizes(32), vec![32, 48, 64, 96, 128, 192, 256]);
        // 阶梯顶：只剩一级
        assert_eq!(ladder_sizes(256), vec![256]);
        // 阶梯内取一级
        assert_eq!(ladder_sizes(96), vec![96, 128, 192, 256]);
    }

    #[test]
    fn ladder_sizes_appends_exact_size_when_not_on_ladder() {
        // 阶梯中没有 33：从 48 起向上，最后追加精确值
        assert_eq!(ladder_sizes(33), vec![48, 64, 96, 128, 192, 256, 33]);
        // 超过阶梯顶：直接请求原值
        assert_eq!(ladder_sizes(257), vec![257]);
    }

    #[test]
    fn bgra_to_rgba_forces_opaque_when_all_alpha_zero() {
        let mut pixels = vec![10, 20, 30, 0, 40, 50, 60, 0];
        bgra_to_rgba(&mut pixels);
        assert_eq!(pixels, vec![30, 20, 10, 255, 60, 50, 40, 255]);
    }

    #[test]
    fn bgra_to_rgba_keeps_alpha_and_swaps_only_red_blue() {
        let mut pixels = vec![10, 20, 30, 200, 0, 0, 0, 1];
        bgra_to_rgba(&mut pixels);
        assert_eq!(pixels, vec![30, 20, 10, 200, 0, 0, 0, 1]);
    }

    #[test]
    fn same_size_returns_source_unchanged() {
        let src = px(10, 20, 30, 255);
        let out = resize_box(&src, 1, 1, 1, 1);
        assert_eq!(out, src);
    }

    #[test]
    fn upscaling_solid_color_keeps_color() {
        // 1×1 放大到 4×4，颜色应当完全不变
        let src = px(200, 100, 50, 255);
        let out = resize_box(&src, 1, 1, 4, 4);
        assert_eq!(out.len(), 4 * 4 * 4);
        assert!(out
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [200, 100, 50, 255]));
    }

    #[test]
    fn downscaling_same_color_keeps_color() {
        // 2×1 全部同色，缩小到 1×1 仍是该颜色
        let mut src = Vec::new();
        src.extend_from_slice(&[10, 20, 30, 255]);
        src.extend_from_slice(&[10, 20, 30, 255]);
        let out = resize_box(&src, 2, 1, 1, 1);
        assert_eq!(out, vec![10, 20, 30, 255]);
    }

    #[test]
    fn downscaling_blends_adjacent_colors() {
        // 2×1 左黑右白，缩小到 1×1 得到中灰（两个像素各占一半）
        let mut src = Vec::new();
        src.extend_from_slice(&[0, 0, 0, 255]);
        src.extend_from_slice(&[255, 255, 255, 255]);
        let out = resize_box(&src, 2, 1, 1, 1);
        assert_eq!(out, vec![127, 127, 127, 255]);
    }

    #[test]
    fn arbitrary_resize_output_length_is_correct() {
        // 3×2 -> 5×5，只验证输出长度与不 panic
        let src = vec![7u8; 3 * 2 * 4];
        let out = resize_box(&src, 3, 2, 5, 5);
        assert_eq!(out.len(), 5 * 5 * 4);
    }
}
