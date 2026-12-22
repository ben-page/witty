use super::dimensions;

#[test]
fn raster_is_a_minimum_and_trailing_line_breaks_do_not_expand_it() {
    assert_eq!(dimensions(br#""1;1;1;6#1;2;100;0;0#1~-"#), Some((1, 6)));
    assert_eq!(dimensions(br#""1;1;4;5@"#), Some((4, 5)));
    assert_eq!(dimensions(br#""1;1;1;1!2~-B"#), Some((2, 8)));
}

#[test]
fn overlaid_bands_count_columns_and_highest_bits_only_once() {
    assert_eq!(dimensions(b"#2!3@$#1B-!3@"), Some((3, 7)));
    assert_eq!(dimensions(b"#255;1;360;50;100??_\r\n-"), Some((3, 6)));
    assert_eq!(dimensions(b"!4096~"), Some((4096, 6)));
}

#[test]
fn rejects_missing_or_overflowing_parameters() {
    for body in [
        b"".as_slice(),
        b"!",
        b"!0~",
        b"!2",
        b"!4294967296~",
        b"!2#",
        b"#",
        b"#256~",
        b"#1;2;0;0~",
        b"#1;1;361;50;100~",
        b"#2;2;101;0;0~",
        b"#0;3;0;0;0~",
        br#""1;1;2~"#,
        b"@%",
        b"#2",
        b"@;",
    ] {
        assert_eq!(dimensions(body), None, "{body:?}");
    }
}

#[test]
fn caps_both_axes_and_overdraw_before_placement() {
    for body in [
        b"!4097~".as_slice(),
        b"@!4096~",
        br#""1;1;1;4097~"#,
        br#""1;1;4097;1~"#,
    ] {
        assert_eq!(dimensions(body), None, "{body:?}");
    }
    let last_band = "-".repeat(682);
    assert_eq!(
        dimensions(format!("{last_band}N").as_bytes()),
        Some((1, 4096))
    );
    assert_eq!(dimensions(format!("{last_band}~").as_bytes()), None);
    assert_eq!(dimensions(&b"!4096~$".repeat(3000)), None);
}

#[test]
fn a_second_raster_cannot_hide_a_conflicting_size() {
    assert_eq!(dimensions(br#""1;1;4097;1"1;1;1;1@"#), None);
}
