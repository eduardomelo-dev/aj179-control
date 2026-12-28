//! What the manager needs from a mouse, whichever firmware it runs.

use std::time::Duration;

use super::link::LinkError;
use super::models::{Caps, Profile};

/// Settings that travel together in one command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Macros,
    Buttons,
    Light,
    Dpi,
    Colors,
    Rate,
    Sensor,
    Power,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Group::Macros => "macros",
            Group::Buttons => "botões",
            Group::Light => "luz",
            Group::Dpi => "DPI",
            Group::Colors => "cores do DPI",
            Group::Rate => "polling",
            Group::Sensor => "sensor",
            Group::Power => "repouso",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The device was unplugged or Windows closed it.
    Gone(u32),
    NoReply,
    /// The reply did not have the expected shape.
    BadReply,
}

impl From<LinkError> for Error {
    fn from(e: LinkError) -> Self {
        Error::Gone(e.0)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Gone(code) => write!(f, "o Windows recusou o acesso (erro {code})"),
            Error::NoReply => f.write_str("o mouse não respondeu"),
            Error::BadReply => f.write_str("o mouse respondeu em um formato inesperado"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Presence {
    pub online: bool,
    pub battery: Option<u8>,
    pub charging: bool,
}

/// Something the mouse reported on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    Presence(Presence),
    Stage { index: usize, count: Option<usize> },
}

pub trait Mouse: Send {
    /// "novo" or "antigo", as in the UI contract.
    fn protocol(&self) -> &'static str;
    fn model(&self) -> String;
    fn firmware(&self) -> String;
    /// Why this app refuses to write to the device, if it does.
    fn write_lock(&self) -> Option<String>;
    fn caps(&self) -> Caps;

    /// Groups in the order the official driver writes them.
    fn groups(&self) -> &'static [Group];
    /// Bytes of each command needed to put the profile's group in the mouse.
    fn encode(&self, group: Group, profile: &Profile) -> Vec<Vec<u8>>;
    fn write(&mut self, group: Group, payloads: &[Vec<u8>]) -> Result<(), Error>;

    /// Current content of the group, or `None` when the mouse cannot tell.
    fn read(&mut self, group: Group) -> Result<Option<Vec<u8>>, Error>;
    fn same(&self, group: Group, profile: &Profile, live: &[u8]) -> bool;
    fn decode(&self, group: Group, live: &[u8], profile: &mut Profile);

    fn factory_reset(&mut self) -> Result<(), Error>;
    fn presence(&mut self) -> Result<Presence, Error>;
    /// Waits for something the mouse reports on its own.
    fn poll(&mut self, wait: Duration) -> Result<Option<Notice>, Error>;

    /// Raw identification bytes, for the diagnostics file.
    fn raw_identity(&self) -> Vec<u8>;
}
