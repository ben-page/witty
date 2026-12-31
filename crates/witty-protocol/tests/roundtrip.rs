//! Every enum `witty-protocol` puts on the wire has a sample of each variant (`tests/samples`). These tests
//! round-trip every sample and pin every variant's index to a literal table (ADR-0029: new variants only, at the
//! end; never reorder).
//!
//! A variant without a sample fails twice. At compile time: each sample set's [`samples::Labels`] is an exhaustive
//! `match`, which a new variant breaks until it has a row. At run time: the index one past the table must fail to
//! decode as an unknown variant, so a variant added to the enum without a table row and a sample makes that decode
//! succeed and names the enum and the missing index.
#![allow(clippy::expect_used, clippy::panic)]
// Tests fill wire structs from `Default` and set the fields a case needs.
#![allow(clippy::field_reassign_with_default)]

mod samples;

use samples::WireEnum;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fmt::Debug;
use witty_protocol::{FrameReader, write_msg};

/// The variant index postcard wrote at the front of `value`'s encoding (a varint).
fn variant_index<T: Serialize>(value: &T) -> u32 {
    let bytes = postcard::to_stdvec(value).expect("encode");
    let mut index = 0u32;
    for (i, byte) in bytes.iter().take(5).enumerate() {
        index |= u32::from(byte & 0x7f) << (7 * i);
        if byte & 0x80 == 0 {
            return index;
        }
    }
    panic!("variant index is not a varint");
}

fn varint(mut n: u32) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let low = u8::try_from(n & 0x7f).expect("seven bits");
        n >>= 7;
        if n == 0 {
            out.push(low);
            return out;
        }
        out.push(low | 0x80);
    }
}

fn round_trips<T>(e: &WireEnum<T>)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let mut wire = Vec::new();
    for (_, sample) in &e.samples {
        write_msg(&mut wire, sample).expect("encode");
    }
    let mut reader = FrameReader::new(wire.as_slice());
    for (variant, sample) in &e.samples {
        let back = reader
            .read_msg::<T>()
            .unwrap_or_else(|err| panic!("{}::{variant} does not decode: {err}", e.name));
        assert_eq!(
            back.as_ref(),
            Some(sample),
            "{}::{variant} does not round-trip",
            e.name
        );
    }
    assert_eq!(
        reader.read_msg::<T>().expect("read end"),
        None,
        "{} wrote more frames than samples",
        e.name
    );
}

fn index_is_pinned<T>(e: &WireEnum<T>)
where
    T: Serialize + DeserializeOwned + Debug,
{
    let name = e.name;
    for (position, (variant, index)) in e.pins.iter().enumerate() {
        assert_eq!(
            usize::try_from(*index).expect("small"),
            position,
            "{name}: the pin table must list {variant} at its declaration position, indices 0..n with no gap"
        );
        assert_eq!(
            e.pins.iter().filter(|(v, _)| v == variant).count(),
            1,
            "{name}: {variant} is pinned twice"
        );
        assert!(
            e.samples.iter().any(|(v, _)| v == variant),
            "{name}::{variant} (index {index}) has no sample"
        );
    }
    for (variant, sample) in &e.samples {
        let Some((_, pinned)) = e.pins.iter().find(|(v, _)| v == variant) else {
            panic!("{name}: a sample is labelled {variant}, which is not in the pin table");
        };
        assert_eq!(
            variant_index(sample),
            *pinned,
            "{name}::{variant} is not at its pinned index {pinned}: the wire changed"
        );
    }
    let missing = u32::try_from(e.pins.len()).expect("small");
    match postcard::from_bytes::<T>(&varint(missing)) {
        Err(postcard::Error::SerdeDeCustom) => {}
        Ok(value) => panic!(
            "{name}: variant index {missing} decodes as {value:?}: a variant was added without a pin and a sample"
        ),
        Err(other) => panic!(
            "{name}: variant index {missing} fails with {other:?}, not as an unknown variant: a variant with a payload was added without a pin and a sample"
        ),
    }
}

fn labels_match<T>(e: &WireEnum<T>) {
    let name = e.name;
    let pinned: Vec<&str> = e.pins.iter().map(|(v, _)| *v).collect();
    assert_eq!(
        e.labels.all, pinned,
        "{name}: the exhaustive label match must name the pinned variants, in order"
    );
    for (variant, sample) in &e.samples {
        assert_eq!(
            (e.labels.label)(sample),
            *variant,
            "{name}: a sample labelled {variant} is another variant"
        );
    }
}

/// Runs `$check` on every wire enum's samples.
macro_rules! every_enum {
    ($check:ident) => {
        $check(&samples::client_msg());
        $check(&samples::server_msg());
        $check(&samples::split_dir());
        $check(&samples::mouse_mode());
        $check(&samples::cursor_shape());
        $check(&samples::mouse_kind());
        $check(&samples::layout_node());
        $check(&samples::branch_view());
        $check(&samples::window_mode_view());
        $check(&samples::workspace_target());
        $check(&samples::git_open());
        $check(&samples::git_query());
        $check(&samples::git_ref_kind());
        $check(&samples::git_answer());
        $check(&samples::git_page());
        $check(&samples::tab_content());
        $check(&samples::close_target());
        $check(&samples::placed_view());
        $check(&samples::status_view());
        $check(&samples::progress_view());
        $check(&samples::entry_state_view());
        $check(&samples::consent_choice());
        $check(&samples::consent_kind_view());
        $check(&samples::consent_about());
        $check(&samples::notify_source_view());
        $check(&samples::urgency_view());
        $check(&samples::occasion_view());
        $check(&samples::attach_to());
        $check(&samples::handoff_request());
        $check(&samples::overview_request());
        $check(&samples::attention_view());
        $check(&samples::kind_change_view());
        $check(&samples::delivery_view());
        $check(&samples::undelivered_view());
        $check(&samples::messages_state_view());
        $check(&samples::launch_cwd());
        $check(&samples::launch_place());
        $check(&samples::color());
        $check(&samples::screen_view());
        $check(&samples::span_kind());
        $check(&samples::pattern_kind());
        $check(&samples::case_mode());
        $check(&samples::direction());
        $check(&samples::search_from());
        $check(&samples::search_outcome());
        $check(&samples::link_target_view());
        $check(&samples::key_kind());
        $check(&samples::key_code());
        $check(&samples::key_name());
    };
}

// `PartialEq` is all the round trip needs, but every wire enum has it.
#[test]
fn every_variant_round_trips() {
    every_enum!(round_trips);
}

#[test]
fn every_variant_index_is_pinned() {
    every_enum!(index_is_pinned);
}

#[test]
fn every_sample_is_the_variant_its_exhaustive_label_names() {
    every_enum!(labels_match);
}
