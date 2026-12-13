// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! `uz-image-push` — push local container images to the registry behind the
//! bastion.

use clap::Parser;
use std::process::ExitCode;
use uz::registry::{Config, Session};

const SUMMARY: &str = "push container images to the registry behind the bastion";

/// Push local container images to the registry behind the bastion.
///
/// Opens an SSH tunnel to the registry through the bastion, logs in, then
/// tags each image under the registry and pushes it.
#[derive(Parser)]
#[command(name = "uz image push", bin_name = "uz image push", version = env!("USECODE_VERSION"))]
struct Cli {
    #[command(flatten)]
    config: Config,

    /// Images to push, as <image>[:tag].
    #[arg(required = true, value_name = "IMAGE")]
    images: Vec<String>,
}

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--summary") {
        println!("{SUMMARY}");
        return ExitCode::SUCCESS;
    }
    let cli = Cli::parse();
    match Session::open(&cli.config).and_then(|s| s.push(&cli.images)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("uz-image-push: {err:#}");
            ExitCode::FAILURE
        }
    }
}
