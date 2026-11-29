// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

#[path = "../version.rs"]
mod version;

fn main() {
    version::emit();
}
