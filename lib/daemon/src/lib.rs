// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! The usecode daemon and its tools. `usecoded` is the one binary on
//! every host: `usecoded run` is the daemon ([`daemon`]), which grows by
//! modules - the WireGuard mesh, the firewall, Kubernetes (k3s) and calling
//! home to usecode.dev. `uc-daemon-ctl` puts it on a host
//! from the control node (`uc daemon install`) and reloads it there
//! (`uc daemon reload`), and `uc-net-mesh` is the mesh's own CLI.
//! Each binary is a thin front over the modules here.

#[macro_use]
pub mod error;

pub mod app;
pub mod apply;
pub mod bundle;
pub mod callhome;
pub mod config;
pub mod daemon;
pub mod firewall;
pub mod flags;
pub mod install;
pub mod inventory;
pub mod iptables;
pub mod keys;
pub mod kube;
pub mod net;
pub mod register;
pub mod relay;
pub mod reload;
pub mod remote;
pub mod setup;
pub mod steer;
pub mod tls;
pub mod wg;
