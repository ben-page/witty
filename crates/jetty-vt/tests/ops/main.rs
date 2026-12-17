//! Behavior of the grid operations through the public API, one module per operation family.

#[path = "../support/common.rs"]
mod shared;

mod charset;
mod common;
mod cursor;
mod edit;
mod elsewhere;
mod erase;
mod resize;
mod save;
mod saved_resize;
mod scroll;
mod sgr;
mod styles;
mod tabs;
