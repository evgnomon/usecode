// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! `uz-mail-pull`: `uz mail pull`, see [`uz::mail::inbox`].

use anyhow::Result;
use clap::Parser;
use std::process::ExitCode;
use uz::mail::inbox;

/// Fetch the new mail of your accounts to this machine.
///
/// The accounts are in ~/.config/usecode/mail.yaml (or UZ_MAIL_CONFIG), the
/// mail goes to ~/.local/share/usecode/mail (or UZ_MAIL_DIR), one .eml file
/// per message. Each pull only fetches what came since the last one, and
/// leaves the mail on the server as it was, unread stays unread.
#[derive(Parser)]
#[command(name = "uz mail pull", bin_name = "uz mail pull", version = env!("USECODE_VERSION"), after_help = EXAMPLES)]
struct Cli {
    /// Only these accounts [default: all of them].
    #[arg(value_name = "ACCOUNT")]
    accounts: Vec<String>,
    /// Only the newest N new messages of each mailbox; the older new ones
    /// are skipped for good. Handy for a first pull of a big mailbox.
    #[arg(long, value_name = "N")]
    last: Option<usize>,
}

const EXAMPLES: &str = "\
Examples:
  uz mail pull
  uz mail pull work
  uz mail pull work --last 200

~/.config/usecode/mail.yaml:
  accounts:
    - name: work
      host: imap.example.com
      user: ada@example.com
      password_secret: mail.work   # a path in `uz secret`
      # port: 993
      # mailboxes: [INBOX, Archive]

The password is UZ_MAIL_PASSWORD_<ACCOUNT> (e.g. UZ_MAIL_PASSWORD_WORK),
else password_secret in the `uz secret` store (secret_store: <name> for a
named one), else asked for. `uz mail view` reads what was pulled.";

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--summary") {
        println!("fetch new mail from your accounts to this machine");
        return ExitCode::SUCCESS;
    }
    let cli = Cli::parse();
    let run = || -> Result<()> {
        tokio::runtime::Runtime::new()?.block_on(inbox::pull(&cli.accounts, cli.last))
    };
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("uz mail pull: {err:#}");
            ExitCode::FAILURE
        }
    }
}
