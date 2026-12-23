//! 网格几何：列数、行切分、拖动落点。全部是纯函数，方便单元测试。
//!
//! 这里的常量与 `ui/app.slint` 里注释标注的网格几何保持一致：
//! 内边距 12、条目间距 8、图标下方的名称区 22（18 文字 + 4 间距）。
//! 标签栏：顶部标签宽 110 + 间距 4、左缘留白 8；左侧标签高 32 + 间距 4、顶缘留白 8。

/// 网格内边距（四周）
pub const GRID_PAD: f32 = 12.0;
/// 条目横向与纵向间距
pub const GRID_SP: f32 = 8.0;
/// 图标下方的名称区高度（18 文字 + 4 间距）
pub const CELL_NAME_AREA: f32 = 22.0;

/// 单个条目的 (宽, 高)，逻辑像素。
pub fn cell_size(icon_size: u32) -> (f32, f32) {
    (icon_size as f32, icon_size as f32 + CELL_NAME_AREA)
}

/// 内容区能放几列。列数随宽度自适应，最窄 1 列；非法输入（宽度为负、图标为 0）回退 1 列。
pub fn grid_columns(content_width: f32, icon_size: u32) -> usize {
    let (cw, _) = cell_size(icon_size.max(1));
    let net = content_width - 2.0 * GRID_PAD;
    if net < cw {
        return 1;
    }
    // n 列需要 n 个条目宽加 n-1 个间距，解出 n = (净宽 + 间距) / (条目宽 + 间距) 向下取整
    ((net + GRID_SP) / (cw + GRID_SP)).floor() as usize
}

/// 把扁平条目按列数切成行。零个条目得零行；`cols` 为 0（防御）按 1 列处理。
pub fn chunk_rows<T: Clone>(items: &[T], cols: usize) -> Vec<Vec<T>> {
    let cols = cols.max(1);
    items.chunks(cols).map(|chunk| chunk.to_vec()).collect()
}

/// 拖动落点：把 viewport 坐标换算成插入下标（0 起，clamp 到现有条目范围内）。
///
/// 单元按 (条目宽 + 间距, 条目高 + 间距) 划分，含内边距；落在间距上算前一个单元。
/// 返回值直接传给 `icondock_core::layout_ops::move_entry`：它先移除原条目再插入，
/// 原位置在落点之前的场景正好落在视觉上的同一格。
pub fn drop_index(pos_x: f32, pos_y: f32, cols: usize, item_count: usize, icon_size: u32) -> usize {
    let (cw, ch) = cell_size(icon_size.max(1));
    let cols = cols.max(1);
    let col = ((pos_x - GRID_PAD) / (cw + GRID_SP)).floor();
    let row = ((pos_y - GRID_PAD) / (ch + GRID_SP)).floor();
    let col = (col.max(0.0) as usize).min(cols - 1);
    let row = row.max(0.0) as usize;
    (row * cols + col).min(item_count.saturating_sub(1))
}

/// 落点单元的指示线位置（viewport 坐标）：竖线画在该单元的左边界上。
pub fn indicator_position(index: usize, cols: usize, icon_size: u32) -> (f32, f32) {
    let (cw, ch) = cell_size(icon_size.max(1));
    let cols = cols.max(1);
    let col = index % cols;
    let row = index / cols;
    (
        GRID_PAD + col as f32 * (cw + GRID_SP) - GRID_SP / 2.0,
        GRID_PAD + row as f32 * (ch + GRID_SP),
    )
}

/// 标签拖动落点：把标签栏内坐标换算成目标下标（0 起，clamp 到现有分页数内）。
/// `unit` 是"标签宽（或高）+ 间距"，`pad` 是标签栏首端留白。
///
/// 权威规格：实际拖动在 app.slint 里用同式表达式实时计算（每帧回调 Rust 太啰嗦），
/// 这个函数承载同一公式并在此做单元测试。
#[allow(dead_code)]
pub fn tab_drop_index(pos: f32, count: usize, unit: f32, pad: f32) -> usize {
    if count == 0 {
        return 0;
    }
    let unit = if unit > 0.0 { unit } else { 1.0 };
    let raw = ((pos - pad) / unit).floor().max(0.0) as usize;
    raw.min(count - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cols(width: f32, icon: u32) -> usize {
        grid_columns(width, icon)
    }

    #[test]
    fn 列数随宽度与图标档位自适应() {
        // 720 宽内容区（净宽 696）：48 档 → (696+8)/56 = 12.6 → 12 列
        assert_eq!(cols(720.0, 48), 12);
        // 64 档 → (696+8)/72 = 9.8 → 9 列
        assert_eq!(cols(720.0, 64), 9);
        // 96 档 → (696+8)/104 = 6.8 → 6 列
        assert_eq!(cols(720.0, 96), 6);
        // 最小面板 480 宽
        assert_eq!(cols(480.0, 48), 8);
        assert_eq!(cols(480.0, 64), 6);
        assert_eq!(cols(480.0, 96), 4);
    }

    #[test]
    fn 列数的边界输入都回退到一列() {
        assert_eq!(cols(0.0, 64), 1);
        assert_eq!(cols(-100.0, 64), 1);
        assert_eq!(cols(30.0, 64), 1, "放不下一格时也是 1 列");
        assert_eq!(cols(720.0, 0), cols(720.0, 1), "图标 0 按最小档处理");
    }

    #[test]
    fn 刚好放下整数列时不算多() {
        // 5 列 64 档需要 5*64 + 4*8 = 352 的条目净宽 → 内容区 352+24 = 376
        assert_eq!(cols(376.0, 64), 5, "5 列需要 5*64+4*8=352 的净宽");
        // 少 1 像素就只有 4 列
        assert_eq!(cols(375.0, 64), 4);
    }

    #[test]
    fn 行切分覆盖空表与余数() {
        let items: [u32; 0] = [];
        assert!(chunk_rows(&items, 4).is_empty(), "零个条目得零行");

        let items = [1, 2, 3, 4, 5, 6, 7, 8];
        // 刚好填满：两行各 4
        assert_eq!(
            chunk_rows(&items, 4),
            vec![vec![1, 2, 3, 4], vec![5, 6, 7, 8]]
        );
        // 多出一行：3 + 3 + 2
        assert_eq!(
            chunk_rows(&items, 3),
            vec![vec![1, 2, 3], vec![4, 5, 6], vec![7, 8]]
        );
        // 单条目单行
        assert_eq!(chunk_rows(&[42], 8), vec![vec![42]]);
        // cols 为 0 的防御：按 1 列逐个一行
        assert_eq!(chunk_rows(&[1, 2], 0), vec![vec![1], vec![2]]);
    }

    #[test]
    fn 落点按网格单元划分并收敛在条目范围内() {
        // 64 档：单元 72x94，pad 12
        // 第 0 格中心 (48, 50) → 0
        assert_eq!(drop_index(48.0, 50.0, 9, 20, 64), 0);
        // 第 2 格（起点 12 + 2*72 = 156，中心 188）→ 2
        assert_eq!(drop_index(188.0, 50.0, 9, 20, 64), 2);
        // 上一格与下一格的交界（间距 148..156 的中点 152）算前一个单元
        assert_eq!(drop_index(152.0, 50.0, 9, 20, 64), 1);
        // 第 0 格左边距外（pad 之内）也算第 0 格
        assert_eq!(drop_index(0.0, 50.0, 9, 20, 64), 0);
        // 第二行第 1 格：y = 12 + 94 + 47 = 153，x = 12 + 72 + 36 = 120 → 9 + 1 = 10
        assert_eq!(drop_index(120.0, 153.0, 9, 20, 64), 10);
        // 越界（右下角之外）收敛到最后一个条目
        assert_eq!(drop_index(9999.0, 9999.0, 9, 20, 64), 19);
        // 空网格任何位置都是 0
        assert_eq!(drop_index(500.0, 500.0, 9, 0, 64), 0);
        // cols 为 0 的防御
        assert_eq!(drop_index(100.0, 100.0, 0, 3, 64), 0);
    }

    #[test]
    fn 指示线画在落点单元左边界() {
        // index 0 → (12 - 4, 12)
        let (x, y) = indicator_position(0, 9, 64);
        assert_eq!((x, y), (8.0, 12.0));
        // index 10 → col 1, row 1 → (12+72-4, 12+94)
        let (x, y) = indicator_position(10, 9, 64);
        assert_eq!((x, y), (80.0, 106.0));
    }

    #[test]
    fn 标签落点按标签宽度划分并收敛() {
        // 顶部标签：unit 114（110 + 4），pad 8
        assert_eq!(tab_drop_index(8.0, 5, 114.0, 8.0), 0);
        assert_eq!(tab_drop_index(70.0, 5, 114.0, 8.0), 0);
        assert_eq!(tab_drop_index(122.0, 5, 114.0, 8.0), 1);
        // 越界收敛到最后一个标签
        assert_eq!(tab_drop_index(9999.0, 5, 114.0, 8.0), 4);
        // 起点之前（负坐标）收敛到 0
        assert_eq!(tab_drop_index(-50.0, 5, 114.0, 8.0), 0);
        // 空标签栏
        assert_eq!(tab_drop_index(100.0, 0, 114.0, 8.0), 0);
        // 左侧标签：unit 36（32 + 4）
        assert_eq!(tab_drop_index(8.0, 3, 36.0, 8.0), 0);
        assert_eq!(tab_drop_index(45.0, 3, 36.0, 8.0), 1);
    }
}
