//! 配色页色卡的数据：从参考站来的八套显示原站的五个色值，所见即原站的卡，
//! 不随主题三值变；原创四套照旧跟亮暗变体走。

use icondock_core::model::ColorFamily;

use super::{build_swatches, slint_color, FamilySwatch};

fn points(card: &FamilySwatch) -> [slint::Color; 5] {
    [card.c0, card.c1, card.c2, card.c3, card.c4]
}

#[test]
fn cards_of_site_families_show_the_site_colors_in_any_theme() {
    let position = |family: ColorFamily| {
        ColorFamily::ALL
            .iter()
            .position(|found| *found == family)
            .expect("家族应当在色卡列表里")
    };
    // 一套亮本色、一套暗本色：主题三值是浅是深，卡上都是原站的那五个色值
    for dark in [false, true] {
        let cards = build_swatches(dark);
        assert_eq!(
            points(&cards[position(ColorFamily::Autumn)]),
            ["#f7e1b8", "#8b4513", "#61300d", "#ff672a", "#ff7a45"].map(slint_color)
        );
        assert_eq!(
            points(&cards[position(ColorFamily::Cyberpunk)]),
            ["#0f0f0f", "#ff6b6b", "#dd4d51", "#00ffff", "#00999b"].map(slint_color)
        );
    }
}

#[test]
fn cards_of_original_families_follow_the_theme() {
    let light = points(&build_swatches(false)[0]);
    let dark = points(&build_swatches(true)[0]);
    assert_ne!(light, dark, "原创家族的色卡应当跟亮暗变体走");
}
