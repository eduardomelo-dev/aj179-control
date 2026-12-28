//! Transport as the protocols see it: one open HID collection.

use std::time::Duration;

/// Windows error code of a refused read or write. The device is most likely gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkError(pub u32);

/// Reports always carry the report ID in the first byte, in both directions.
pub trait Link: Send {
    /// Sends one output report, padding or trimming it to the size the device declares.
    fn write(&mut self, report: &[u8]) -> Result<(), LinkError>;

    /// Next input report, or `None` when nothing arrives in time.
    fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, LinkError>;

    fn set_feature(&mut self, report: &[u8]) -> Result<(), LinkError>;

    fn get_feature(&mut self, report_id: u8, len: usize) -> Result<Vec<u8>, LinkError>;
}
