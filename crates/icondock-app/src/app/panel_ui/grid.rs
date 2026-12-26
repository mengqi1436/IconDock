//! 网格几何：列数、行切分、拖动落点。全部是纯函数，方便单元测试。
//!
//! 这里的常量是网格与标签栏几何的**唯一来源**：落点换算直接用它们，
//! 界面侧由 `apply_look` 通过 App 的属性取得（`ui/app.slint` 只引用属性，不另写数值），
//! 所以画出来的位置和算出来的落点不会对不上。
//! 数值取自苹果官网的设计规范：间距按 4/8 的节奏，留白从宽。

/// 网格内边距（四周）
pub const GRID_PAD: f32 = 20.0;
/// 条目横向与纵向间距
pub const GRID_SP: f32 = 16.0;
/// 图标下方的名称区高度（18 文字 + 4 间距）
pub const CELL_NAME_AREA: f32 = 22.0;
/// 格子宽度的下限：小图标档（如 32px）格子若跟着图标缩，标签只剩两字的空间，
/// 三字以上的名称全部截断；保底到默认档的 64px，让标签至少放四个字
pub const CELL_MIN_W: f32 = 64.0;

/// 顶部标签栏的高度
pub const TAB_BAR_H: f32 = 52.0;
/// 左侧标签栏的宽度
pub const TAB_BAR_W: f32 = 132.0;
/// 标签芯片的高
pub const TAB_CHIP_H: f32 = 36.0;
/// 顶部模式下每个标签芯片的宽（左侧模式的芯片撑满标签栏，恰好也是这个数）
pub const TAB_CHIP_W: f32 = 108.0;
/// 标签芯片之间的间距
pub const TAB_GAP: f32 = 8.0;
/// 标签栏首端的留白
pub const TAB_PAD: f32 = 12.0;

/// 添加窗口每行放几个条目。窗口宽 580，去掉内边距后每个条目约 176 宽，
/// 放得下图标和两行文字。不能沿用面板的列数：那是给 64 像素的图标格算的，
/// 放到这里每个条目只剩几十像素
pub const ADD_ROW_CELLS: usize = 3;

/// 单个条目的 (宽, 高)，逻辑像素。宽度不小于 [`CELL_MIN_W`]：图标可以小，
/// 标签的阅读宽度不能跟着缩
pub fn cell_size(icon_size: u32) -> (f32, f32) {
    let w = (icon_size as f32).max(CELL_MIN_W);
    (w, icon_size as f32 + CELL_NAME_AREA)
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
/// 实际拖动在 app.slint 里用同式表达式实时计算（每帧回调 Rust 太啰嗦），
/// 它引用的尺寸就是本模块的常量经 App 属性下发的；这个函数承载同一公式并在此做单元测试。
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
        // 格子宽有 64 的保底：48 及以下的档位都按 64 宽算列数。
        // 720 宽内容区（净宽 680）：48/64 档 → (680+16)/80 = 8.7 → 8 列
        assert_eq!(cols(720.0, 32), 8);
        assert_eq!(cols(720.0, 48), 8);
        assert_eq!(cols(720.0, 64), 8);
        // 96 档 → (680+16)/112 = 6.2 → 6 列
        assert_eq!(cols(720.0, 96), 6);
        // 最小面板 480 宽（净宽 440）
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
        // 5 列 64 档需要 5*64 + 4*16 = 384 的条目净宽 → 内容区 384+40 = 424
        assert_eq!(cols(424.0, 64), 5, "5 列需要 5*64+4*16=384 的净宽");
        // 少 1 像素就只有 4 列
        assert_eq!(cols(423.0, 64), 4);
    }

    #[test]
    fn 小图标档格子宽度有标签保底() {
        // 64 以下的图标档格子宽保底到 CELL_MIN_W：标签至少放四个字
        assert_eq!(cell_size(32).0, CELL_MIN_W);
        assert_eq!(cell_size(48).0, CELL_MIN_W);
        // 64 起格子宽等于图标
        assert_eq!(cell_size(64).0, 64.0);
        assert_eq!(cell_size(96).0, 96.0);
        // 高度始终是图标加名称区，不随宽度保底变
        assert_eq!(cell_size(32).1, 32.0 + CELL_NAME_AREA);
    }

    #[test]
    fn 网格画得下算出来的列数() {
        // 界面按"n 个格子加 n-1 个间距"排一行。常量怎么改，这一行都不该超出内容区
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
                // 再多一列就一定放不下，否则列数算少了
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
        // 64 档：单元 80x102（图标 64 + 名称区 22 + 间距 16），内边距 20
        // 第 0 格中心 (20+40, 20+43) → 0
        assert_eq!(drop_index(60.0, 63.0, 8, 20, 64), 0);
        // 第 2 格（起点 20 + 2*80 = 180，中心 220）→ 2
        assert_eq!(drop_index(220.0, 63.0, 8, 20, 64), 2);
        // 第 1 格与第 2 格的交界（间距 164..180 的中点 172）算前一个单元
        assert_eq!(drop_index(172.0, 63.0, 8, 20, 64), 1);
        // 第 0 格左边距外（内边距之内）也算第 0 格
        assert_eq!(drop_index(0.0, 63.0, 8, 20, 64), 0);
        // 第二行第 1 格：y = 20 + 102 + 43 = 165，x = 20 + 80 + 40 = 140 → 8 + 1 = 9
        assert_eq!(drop_index(140.0, 165.0, 8, 20, 64), 9);
        // 越界（右下角之外）收敛到最后一个条目
        assert_eq!(drop_index(9999.0, 9999.0, 8, 20, 64), 19);
        // 空网格任何位置都是 0
        assert_eq!(drop_index(500.0, 500.0, 8, 0, 64), 0);
        // cols 为 0 的防御
        assert_eq!(drop_index(100.0, 100.0, 0, 3, 64), 0);
    }

    #[test]
    fn 指示线画在落点单元左边界() {
        // index 0 → (20 - 8, 20)
        let (x, y) = indicator_position(0, 8, 64);
        assert_eq!((x, y), (12.0, 20.0));
        // index 10 → col 2, row 1 → (20+160-8, 20+102)
        let (x, y) = indicator_position(10, 8, 64);
        assert_eq!((x, y), (172.0, 122.0));
    }

    #[test]
    fn 标签落点按标签宽度划分并收敛() {
        // 顶部标签：芯片宽 108 + 间距 8，首端留白 12
        let (unit, pad) = (TAB_CHIP_W + TAB_GAP, TAB_PAD);
        assert_eq!(tab_drop_index(12.0, 5, unit, pad), 0);
        assert_eq!(tab_drop_index(80.0, 5, unit, pad), 0);
        assert_eq!(tab_drop_index(128.0, 5, unit, pad), 1);
        // 越界收敛到最后一个标签
        assert_eq!(tab_drop_index(9999.0, 5, unit, pad), 4);
        // 起点之前（负坐标）收敛到 0
        assert_eq!(tab_drop_index(-50.0, 5, unit, pad), 0);
        // 空标签栏
        assert_eq!(tab_drop_index(100.0, 0, unit, pad), 0);
        // 左侧标签：芯片高 36 + 间距 8
        let (unit, pad) = (TAB_CHIP_H + TAB_GAP, TAB_PAD);
        assert_eq!(tab_drop_index(12.0, 3, unit, pad), 0);
        assert_eq!(tab_drop_index(56.0, 3, unit, pad), 1);
    }

    #[test]
    fn 标签芯片在标签栏里摆得下() {
        // 顶部：芯片夹在标签栏高度里，上下留白相等且不为负。常量之间的比较放在编译期
        const { assert!(TAB_BAR_H > TAB_CHIP_H, "标签栏要比芯片高") };
        // 左侧：芯片撑满标签栏宽度减去两侧留白，正好是顶部模式的芯片宽，
        // 这样两种模式下"芯片宽 108"是同一个数
        assert_eq!(TAB_BAR_W - 2.0 * TAB_PAD, TAB_CHIP_W);
    }
}
