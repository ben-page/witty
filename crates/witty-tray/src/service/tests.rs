#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::TrayError;
use crate::fixtures::{one, term, tid};
use crate::menu::TrayAction;
use crate::model::{Notification, Shown};
use crate::ports::{
    ConfigWriter, HintStore, NotificationClient, Notifier, ShownStore, Starter, TrayIcon,
};
use crate::shown::ShownRecord;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use witty_protocol::{NotificationView, StatusView, WorkspaceId};

use crossbeam_channel::{bounded, unbounded};

mod clicks;
mod ends;
mod exit;
mod fakes;
mod harness;
mod hints;
mod menu;
mod restart;
mod servers;
mod settings;
mod switching;
mod timer;
mod tokens;
mod waits;

use fakes::*;
use harness::*;
use timer::*;
use waits::*;
