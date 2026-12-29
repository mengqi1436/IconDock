//! 网格几何与拖动落点计算。
//!
//! 网格和标签栏尺寸只在这里定义：界面由 `apply_look` 读取这些常量，落点换算也用同一组，
//! 避免画出来的位置和算出来的拖放位置对不上。

/// 网格四周内边距
pub const GRID_PAD: f32 = 20.0;
/// 条目横向与纵向间距
pub const GRID_SP: f32 = 16.0;
/// 图标下方名称区高度
pub const CELL_NAME_AREA: f32 = 22.0;
/// 格子最小宽度：小图标档格子不跟着缩窄，名称才放得下四个字
pub const CELL_MIN_W: f32 = 64.0;

/// 顶部标签栏高度
pub const TAB_BAR_H: f32 = 52.0;
/// 左侧标签栏宽度
pub const TAB_BAR_W: f32 = 132.0;
/// 标签芯片高度
pub const TAB_CHIP_H: f32 = 36.0;
/// 顶部标签芯片宽度（左侧模式芯片撑满栏宽，也等于这个数）
pub const TAB_CHIP_W: f32 = 108.0;
/// 标签芯片间距
pub const TAB_GAP: f32 = 8.0;
/// 标签栏首端留白
pub const TAB_PAD: f32 = 12.0;

/// 添加窗口每行条目数。窗口宽 580，一行三个才放得下两行文字；不能沿用面板按小图标算的列数。
pub const ADD_ROW_CELLS: usize = 3;

/// 单个格子的 (宽, 高)，逻辑像素；宽度不小于 [`CELL_MIN_W`]，免得小图标档名称被截断。
pub fn cell_size(icon_size: u32) -> (f32, f32) {
    let w = (icon_size as f32).max(CELL_MIN_W);
    (w, icon_size as f32 + CELL_NAME_AREA)
}

/// 内容区能放几列，最窄 1 列；宽度放不下或图标尺寸异常时也是 1 列。
pub fn grid_columns(content_width: f32, icon_size: u32) -> usize {
    let (cw, _) = cell_size(icon_size.max(1));
    let net = content_width - 2.0 * GRID_PAD;
    if net < cw {
        return 1;
    }
    ((net + GRID_SP) / (cw + GRID_SP)).floor() as usize
}

/// 按列数切成行；`cols` 为 0 时按 1 列处理。
pub fn chunk_rows<T: Clone>(items: &[T], cols: usize) -> Vec<Vec<T>> {
    let cols = cols.max(1);
    items.chunks(cols).map(|chunk| chunk.to_vec()).collect()
}

/// 把面板内坐标换算成插入下标，并限制在现有条目范围内。
/// 落在间距上算前一个格子；返回值传给 `move_entry`（它先移除原条目再插入）。
pub fn drop_index(pos_x: f32, pos_y: f32, cols: usize, item_count: usize, icon_size: u32) -> usize {
    let (cw, ch) = cell_size(icon_size.max(1));
    let cols = cols.max(1);
    let col = ((pos_x - GRID_PAD) / (cw + GRID_SP)).floor();
    let row = ((pos_y - GRID_PAD) / (ch + GRID_SP)).floor();
    let col = (col.max(0.0) as usize).min(cols - 1);
    let row = row.max(0.0) as usize;
    (row * cols + col).min(item_count.saturating_sub(1))
}

/// 落点指示线的 (x, y)（面板坐标），竖线画在该格左边界。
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

#[cfg(test)]
mod tests {
    use super::*;

    fn cols(width: f32, icon: u32) -> usize {
        grid_columns(width, icon)
    }

    #[test]
    fn 列数随宽度与图标档位自适应() {
        assert_eq!(cols(720.0, 32), 8);
        assert_eq!(cols(720.0, 48), 8);
        assert_eq!(cols(720.0, 64), 8);
        assert_eq!(cols(720.0, 96), 6);
        assert_eq!(cols(480.0, 48), 5);
        assert_eq!(cols(480.0, 64), 5);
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
        assert_eq!(cols(424.0, 64), 5, "5 列需要 5*64+4*16=384 的净宽");
        assert_eq!(cols(423.0, 64), 4);
    }

    #[test]
    fn 小图标档格子宽度有标签保底() {
        assert_eq!(cell_size(32).0, CELL_MIN_W);
        assert_eq!(cell_size(48).0, CELL_MIN_W);
        assert_eq!(cell_size(64).0, 64.0);
        assert_eq!(cell_size(96).0, 96.0);
        assert_eq!(cell_size(32).1, 32.0 + CELL_NAME_AREA);
    }

    #[test]
    fn 网格画得下算出来的列数() {
        for width in [480.0, 588.0, 720.0] {
            for icon in [32u32, 48, 64, 96] {
                let cell_w = cell_size(icon).0;
                let n = cols(width, icon) as f32;
                let used = n * cell_w + (n - 1.0) * GRID_SP;
                assert!(
                    used <= width - 2.0 * GRID_PAD,
                    "宽 {width}、图标 {icon}：{n} 列占 {used}，超出净宽 {}",
                    width - 2.0 * GRID_PAD
                );
                let more = used + GRID_SP + cell_w;
                assert!(
                    more > width - 2.0 * GRID_PAD,
                    "宽 {width}、图标 {icon}：还能再放一列"
                );
            }
        }
    }

    #[test]
    fn 行切分覆盖空表与余数() {
        let items: [u32; 0] = [];
        assert!(chunk_rows(&items, 4).is_empty(), "零个条目得零行");

        let items = [1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(
            chunk_rows(&items, 4),
            vec![vec![1, 2, 3, 4], vec![5, 6, 7, 8]]
        );
        assert_eq!(
            chunk_rows(&items, 3),
            vec![vec![1, 2, 3], vec![4, 5, 6], vec![7, 8]]
        );
        assert_eq!(chunk_rows(&[42], 8), vec![vec![42]]);
        assert_eq!(chunk_rows(&[1, 2], 0), vec![vec![1], vec![2]]);
    }

    #[test]
    fn 落点按网格单元划分并收敛在条目范围内() {
        assert_eq!(drop_index(60.0, 63.0, 8, 20, 64), 0);
        assert_eq!(drop_index(220.0, 63.0, 8, 20, 64), 2);
        assert_eq!(drop_index(172.0, 63.0, 8, 20, 64), 1);
        assert_eq!(drop_index(0.0, 63.0, 8, 20, 64), 0);
        assert_eq!(drop_index(140.0, 165.0, 8, 20, 64), 9);
        assert_eq!(drop_index(9999.0, 9999.0, 8, 20, 64), 19);
        assert_eq!(drop_index(500.0, 500.0, 8, 0, 64), 0);
        assert_eq!(drop_index(100.0, 100.0, 0, 3, 64), 0);
    }

    #[test]
    fn 指示线画在落点单元左边界() {
        let (x, y) = indicator_position(0, 8, 64);
        assert_eq!((x, y), (12.0, 20.0));
        let (x, y) = indicator_position(10, 8, 64);
        assert_eq!((x, y), (172.0, 122.0));
    }

    #[test]
    fn 标签芯片在标签栏里摆得下() {
        const { assert!(TAB_BAR_H > TAB_CHIP_H, "标签栏要比芯片高") };
        assert_eq!(TAB_BAR_W - 2.0 * TAB_PAD, TAB_CHIP_W);
    }
}
