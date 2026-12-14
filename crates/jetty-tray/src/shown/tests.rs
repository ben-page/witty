#![allow(clippy::unwrap_used)]

use super::*;

fn entry(id: u32, server: &str) -> (u32, String) {
    (id, server.into())
}

mod file;
mod record;
