// License-Identifier: HGL
// Copyright (C) The uzcode Authors (see AUTHORS)

//! `uz daemon`: see [`uz::groups::DAEMON`].

fn main() -> std::process::ExitCode {
    uz::group::main(&uz::groups::DAEMON)
}
