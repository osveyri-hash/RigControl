//! The edge to the hardware on Windows: finding the microphone among the HID
//! devices and moving packets through hidapi. Replaces upstream's Linux hidraw
//! transport; the names (`Transport`, `Hidraw`) are kept so the rest of the
//! crate stays unchanged.

use std::ffi::CString;
use std::io;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hidapi::{HidApi, HidDevice, HidError};

use crate::model::MicModel;
use crate::protocol::{self, Packet, PRODUCT_IDS, VENDOR_ID};
use crate::{Error, Result};

/// Moves packets to and from the device. Both ends work through `&self`, so
/// one thread can read while another writes.
pub trait Transport: Send + Sync {
    fn send(&self, packet: &Packet) -> io::Result<()>;
    /// One packet from the device, or `None` when nothing came in `timeout`.
    fn recv(&self, timeout: Duration) -> io::Result<Option<Vec<u8>>>;
}

/// A failed read or write means the microphone is gone, like POLLHUP on Linux.
fn gone(e: HidError) -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, e.to_string())
}

fn write_packet(dev: &HidDevice, numbered: bool, packet: &Packet) -> io::Result<()> {
    if numbered {
        // PD200X / PD100X: the first byte (0x4B) is the HID report id, as hidapi expects.
        if dev.write(packet).is_ok() {
            return Ok(());
        }
        // Windows refuses a buffer longer than the output report; try without the last byte.
        dev.write(&packet[..64]).map(|_| ()).map_err(gone)
    } else {
        // PD300X: no report ids, so hidapi wants a leading zero and 0x4B is data.
        let mut buf = [0u8; 65];
        buf[1..].copy_from_slice(&packet[..64]);
        if dev.write(&buf).is_ok() {
            return Ok(());
        }
        dev.write(&buf[..64]).map(|_| ()).map_err(gone)
    }
}

fn read_packet(dev: &HidDevice, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
    let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
    let mut buf = [0u8; 256];
    let n = dev.read_timeout(&mut buf, ms).map_err(gone)?;
    Ok(if n == 0 { None } else { Some(buf[..n].to_vec()) })
}

/// Whether this HID collection is the one that speaks the register protocol:
/// it answers a query for the gain (or sends level reports on its own).
fn answers(reader: &HidDevice, writer: &HidDevice, numbered: bool) -> bool {
    if write_packet(writer, numbered, &protocol::query(protocol::reg::GAIN)).is_err() {
        return false;
    }
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        match read_packet(reader, Duration::from_millis(100)) {
            Ok(Some(raw)) if protocol::parse(&raw).is_some() || protocol::is_ack(&raw) => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

/// The open microphone. Two handles to the same HID collection, one to read
/// and one to write, so a blocking read never holds up a write. The name is
/// upstream's.
pub struct Hidraw {
    reader: Mutex<HidDevice>,
    writer: Mutex<HidDevice>,
    numbered: bool,
}

/// The collection that answered last time: it is tried first, so the next visit loses no time on the others.
static LAST: Mutex<Option<CString>> = Mutex::new(None);

impl Hidraw {
    /// Opens the microphone if it is plugged in.
    pub fn open_system() -> Result<(Hidraw, MicModel)> {
        let api = HidApi::new().map_err(|e| Error::Io(io::Error::new(io::ErrorKind::Other, e.to_string())))?;
        Self::open_in(&api)
    }

    /// The same with a device list that is already there.
    pub fn open_in(api: &HidApi) -> Result<(Hidraw, MicModel)> {
        // Windows lists every top-level HID collection of the microphone as its own device.
        let mut found: Vec<(CString, u16, u16)> = api
            .device_list()
            .filter(|d| d.vendor_id() == VENDOR_ID && PRODUCT_IDS.contains(&d.product_id()))
            .map(|d| (d.path().to_owned(), d.product_id(), d.usage_page()))
            .collect();
        if found.is_empty() {
            return Err(Error::NotFound);
        }
        // Vendor-defined usage pages first: the register protocol lives there.
        let last = LAST.lock().unwrap_or_else(|e| e.into_inner()).clone();
        found.sort_by_key(|(path, _, page)| (last.as_ref() != Some(path), *page < 0xFF00));

        let mut fallback: Option<(HidDevice, HidDevice, MicModel)> = None;
        let mut chosen: Option<(HidDevice, HidDevice, MicModel)> = None;
        let mut last_error: Option<HidError> = None;
        for (path, pid, _) in &found {
            let model = MicModel::from_product_id(*pid);
            let numbered = model != MicModel::Pd300x;
            let (reader, writer) = match (api.open_path(path), api.open_path(path)) {
                (Ok(r), Ok(w)) => (r, w),
                (Err(e), _) | (_, Err(e)) => {
                    last_error = Some(e);
                    continue;
                }
            };
            if answers(&reader, &writer, numbered) {
                *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(path.clone());
                chosen = Some((reader, writer, model));
                break;
            }
            if fallback.is_none() {
                fallback = Some((reader, writer, model));
            }
        }
        match chosen.or(fallback) {
            Some((reader, writer, model)) => Ok((
                Hidraw {
                    reader: Mutex::new(reader),
                    writer: Mutex::new(writer),
                    numbered: model != MicModel::Pd300x,
                },
                model,
            )),
            None => Err(match last_error {
                Some(e) => Error::Io(io::Error::new(io::ErrorKind::Other, e.to_string())),
                None => Error::NotFound,
            }),
        }
    }
}

impl Transport for Hidraw {
    fn send(&self, packet: &Packet) -> io::Result<()> {
        let dev = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        write_packet(&dev, self.numbered, packet)
    }

    fn recv(&self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        let dev = self.reader.lock().unwrap_or_else(|e| e.into_inner());
        read_packet(&dev, timeout)
    }
}
