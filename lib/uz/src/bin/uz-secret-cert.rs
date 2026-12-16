// License-Identifier: HGL
// Copyright (C) The uzcode Authors (see AUTHORS)

//! `uz secret cert`: see [`uz::groups::CERT`].

fn main() -> std::process::ExitCode {
    uz::group::main(&uz::groups::CERT)
}
