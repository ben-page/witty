use super::decode;
use egui::Color32;

#[test]
fn red_column_survives_a_trailing_line_break() {
    let image = decode(br#""1;1;1;6#1;2;100;0;0#1~-"#, 1, 6).unwrap();
    assert_eq!(image.resolution(), [1, 6]);
    assert_eq!(image.pixels(), [Color32::RED; 6]);
}

#[test]
fn unset_bits_preserve_earlier_passes_and_empty_pixels_are_transparent() {
    let image = decode(b"#2!3@$#1B-!3@", 3, 7).unwrap();
    let blue = Color32::from_rgb(51, 51, 204);
    let red = Color32::from_rgb(204, 33, 33);
    let clear = Color32::TRANSPARENT;
    assert_eq!(image.pixels()[..6], [blue, red, red, blue, clear, clear]);
    assert_eq!(image.pixels()[6..18], [clear; 12]);
    assert_eq!(image.pixels()[18..], [blue; 3]);
}

#[test]
fn high_bits_and_empty_columns_use_the_declared_stride() {
    let image = decode(br#""1;1;4;6#255;2;50;0;100??_"#, 4, 6).unwrap();
    assert_eq!(image.pixels()[22], Color32::from_rgb(128, 0, 255));
    assert_eq!(image.pixels()[23], Color32::TRANSPARENT);
    assert_eq!(image.pixels()[..22], [Color32::TRANSPARENT; 22]);
}

#[test]
fn hls_starts_at_blue_and_register_changes_apply_to_later_pixels() {
    let image = decode(
        b"#7;1;360;50;100@#7;1;120;50;100@#7;1;240;50;100@#7;1;180;50;0@",
        4,
        1,
    )
    .unwrap();
    assert_eq!(
        image.pixels(),
        [
            Color32::BLUE,
            Color32::RED,
            Color32::GREEN,
            Color32::from_gray(128)
        ]
    );
}

#[test]
fn rejects_bad_dimensions_and_runs_even_if_the_peer_passed_them_through() {
    for (body, width, height) in [
        (b"~".as_slice(), 1, 5),
        (b"!4097@", 4097, 1),
        (b"@", u32::MAX, u32::MAX),
        (b"@", 0, 1),
        (b"@", 1, 0),
        (b"!2@", 1, 1),
        (br#""1;1;4;6@"#, 3, 6),
        (b"!0~", 1, 6),
        (b"!4294967296~", 1, 6),
        (b"!", 1, 6),
        (b"#256@", 1, 1),
        (b"#1;1;361;50;100~", 1, 6),
        (b"#2;2;101;0;0~", 1, 6),
        (b"#1;2;0;0~", 1, 6),
        (b"@%", 1, 1),
        (b"#1", 1, 1),
    ] {
        assert!(decode(body, width, height).is_none(), "{body:?}");
    }
}

#[test]
fn pathological_repeat_overdraw_has_a_fixed_budget() {
    assert!(decode(&b"!4096~$".repeat(3000), 4096, 6).is_none());
}

#[test]
fn a_second_raster_cannot_override_the_first() {
    assert!(decode(br#""1;1;1;1"1;1;1;1@"#, 1, 1).is_none());
}
