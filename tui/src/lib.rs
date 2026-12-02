// SPDX-License-Identifier: Apache-2.0
//! Planner Explorer's terminal app (spec section 10.1). The binary is a thin wrapper around [`cli::main_with`];
//! the interactive app is a terminal-free state machine ([`app::App`]) rendered by [`ui::draw`], so tests drive it
//! with ratatui's `TestBackend`.

pub mod app;
pub mod browser;
pub mod cli;
pub mod editor;
pub mod markdown;
pub mod term;
pub mod ui;
