//! One modal editor for local and remote sessions. Each protocol has its own
//! draft. Only an explicit submit may start a process or open a device.
use super::*;
use crate::devices::{Device, Target};
use forge_remote::profiles::{self, Profile};
use forge_terminal::{FlowControl, LineEnding, Parity, SerialConfig, StopBits};
use form::{Field, Intent, Plan};
pub(crate) use form::{Form, Kind};
mod actions;
mod form;
mod navigation;
mod panel;
mod ports;
mod smoke;
#[cfg(test)]
mod tests;
