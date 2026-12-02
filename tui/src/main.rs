// SPDX-License-Identifier: Apache-2.0
//! `planner-explorer`: the terminal app and its scripting subcommands.

fn main() {
    let code = std::panic::catch_unwind(|| planner_tui::cli::main_with(std::env::args().collect())).unwrap_or(2);
    std::process::exit(code);
}
