"""从源图生成程序图标与托盘图标。

用法（在仓库根目录）：python scripts/make-icons.py
依赖 Pillow，只在换图标时用，构建不需要它。

- 源图：assets/IconDock.jpeg（2026-12-27 已移出仓库；重新生成前先从 git 历史取回：
  `git show 0ae6796:assets/IconDock.jpeg > assets/IconDock.jpeg`）
- 输出：crates/icondock-app/resources/IconDock.ico（编进 exe：资源管理器里显示的文件图标）
        crates/icondock-app/ui/icon.png（托盘图标，也是各窗口 icon 属性用的图。界面库把托盘图
        原样交给系统、由系统缩放到显示尺寸，所以这里直接给显示尺寸的图，而不是让系统去缩一张大图）
"""

from pathlib import Path

from PIL import Image, ImageDraw, ImageEnhance, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "assets" / "IconDock.jpeg"
ICO = ROOT / "crates" / "icondock-app" / "resources" / "IconDock.ico"
TRAY = ROOT / "crates" / "icondock-app" / "ui" / "icon.png"

# 取景（中心的 x、y，正方形边长），坐标都在 2048 见方的源图里。
# 以收纳架为主体来取中心：源图里光环往左下绕出去，按"整个图案"取中心的话架子会偏左上。
# 架子连描边和投影占 x 248..1782、y 368..1772，其中投影在下方，所以中心比它的正中略靠上。
# 大尺寸留足空白、光环完整；小尺寸把主体放大，不然缩到 32 像素以下只剩一个白块
WIDE = (1015, 1026, 1900)
TIGHT = (1015, 1040, 1620)
ICO_SIZES = (16, 20, 24, 32, 40, 48, 64, 256)
TRAY_SIZE = 32
# 圆角半径占边长的比例
RADIUS = 0.225


def render(size: int, frame: tuple[int, int, int]) -> Image.Image:
    """按取景裁出源图、缩到 size 见方，四角裁圆，圆角外透明。"""
    cx, cy, side = frame
    half = side / 2
    box = (round(cx - half), round(cy - half), round(cx + half), round(cy + half))
    im = Image.open(SOURCE).convert("RGB").crop(box)
    im = im.resize((size, size), Image.LANCZOS)
    # 缩小之后补一点锐度；很小的几档再提一点饱和度，不然彩色的格子会发灰
    im = im.filter(ImageFilter.UnsharpMask(radius=1, percent=70, threshold=2))
    if size <= 32:
        im = ImageEnhance.Color(im).enhance(1.15)
    # 遮罩先按 8 倍画再缩小，圆角的边缘才平滑
    mask = Image.new("L", (size * 8, size * 8), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        (0, 0, size * 8 - 1, size * 8 - 1), radius=round(RADIUS * size * 8), fill=255
    )
    out = im.convert("RGBA")
    out.putalpha(mask.resize((size, size), Image.LANCZOS))
    return out


def main() -> None:
    images = {size: render(size, TIGHT if size <= 32 else WIDE) for size in ICO_SIZES}

    ICO.parent.mkdir(parents=True, exist_ok=True)
    # 每一档都给现成的图，不让图像库自己从大图缩（它的缩法不带锐化，小尺寸会糊）
    images[256].save(
        ICO,
        format="ICO",
        sizes=[(size, size) for size in ICO_SIZES],
        append_images=list(images.values()),
    )
    images[TRAY_SIZE].save(TRAY)
    print(f"已生成 {ICO.relative_to(ROOT)}（{ICO.stat().st_size} 字节，{len(ICO_SIZES)} 档）")
    print(f"已生成 {TRAY.relative_to(ROOT)}（{TRAY_SIZE}x{TRAY_SIZE}）")


if __name__ == "__main__":
    main()
