// License-Identifier: HGL
// Copyright (C) The uzcode Authors (see AUTHORS)

#[path = "../version.rs"]
mod version;

fn main() {
    version::emit();
}
