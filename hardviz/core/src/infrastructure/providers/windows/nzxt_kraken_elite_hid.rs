//! NZXT Kraken 2023 Elite External Sensor Device provider on Windows
//! (#2527): a passive, shared read-only HID reader.
//!
//! Implemented from
//! `docs/specs/sensors/cooler-nzxt-kraken-2023-elite-windows-hid.md`
//! revision 1. The gates, decode and time bounds live in
//! `providers/nzxt_kraken_elite.rs`; this module owns the OS access:
//!
//! - Enumeration with `HidD_GetHidGuid` and the SetupDi functions, with the
//!   identity and collection gates on zero-access handles only.
//! - One reader thread per qualifying collection while readings are
//!   requested. It opens the collection with `GENERIC_READ` and
//!   `FILE_SHARE_READ | FILE_SHARE_WRITE`, keeps exactly one overlapped
//!   `ReadFile` pending, and never writes, gets, sets or flushes a report.
//! - Times come from `QueryUnbiasedInterruptTime`, which excludes sleep.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::Devices::DeviceAndDriverInstallation::{
  DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO, SP_DEVICE_INTERFACE_DATA,
  SP_DEVICE_INTERFACE_DETAIL_DATA_W, SetupDiDestroyDeviceInfoList,
  SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
  HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS, HidD_FreePreparsedData,
  HidD_GetAttributes, HidD_GetHidGuid, HidD_GetPreparsedData, HidP_GetCaps,
  PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{
  CloseHandle, ERROR_IO_PENDING, ERROR_NO_MORE_ITEMS, GENERIC_READ, HANDLE,
  WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Storage::FileSystem::{
  CreateFileW, FILE_FLAG_OVERLAPPED, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ,
  FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;
use windows::core::{GUID, PCWSTR};

use crate::infrastructure::providers::external_sensor_device::ExternalSensorDeviceProvider;
use crate::infrastructure::providers::nzxt_kraken_elite::{
  self as rules, CloseReason, EndpointReading, INPUT_REPORT_LENGTH, ReadSession,
  ReaderControl,
};
use crate::log_warn;
use crate::models::ExternalSensorDevice;
use crate::utils::sync::lock_unpoisoned;

/// How often the provider enumerates HID interfaces while it is sampled.
/// Equal to the retry delay, so a removed cooler disappears and a plugged-in
/// one appears within one retry period.
const ENUMERATION_INTERVAL: Duration = rules::RETRY_DELAY;
/// Longest single wait on a pending read, so the reader notices a release,
/// a lapse or a shutdown without a completion.
const MAX_WAIT_SLICE: Duration = Duration::from_millis(250);

/// The reader's view of one collection, shared with the provider.
struct Shared {
  control: Mutex<ReaderControl>,
  /// Set when the provider drops the collection or shuts down.
  stop: AtomicBool,
}

struct Endpoint {
  qualified: bool,
  shared: Arc<Shared>,
}

/// The Windows Kraken 2023 Elite provider. Holds one entry per
/// identity-matched collection, keyed by device path, which identifies a
/// collection only within a session.
pub struct NzxtKrakenEliteHidProvider {
  endpoints: BTreeMap<String, Endpoint>,
  last_enumeration: Option<Duration>,
}

impl NzxtKrakenEliteHidProvider {
  pub fn new() -> Self {
    Self {
      endpoints: BTreeMap::new(),
      last_enumeration: None,
    }
  }

  fn refresh_endpoints(&mut self, now: Duration) -> Result<(), String> {
    let due = self
      .last_enumeration
      .is_none_or(|last| now.saturating_sub(last) >= ENUMERATION_INTERVAL);
    if !due {
      return Ok(());
    }
    let found = enumerate_collections()?;
    self.last_enumeration = Some(now);

    self.endpoints.retain(|path, endpoint| {
      let present = found.contains_key(path);
      if !present {
        endpoint.shared.stop.store(true, Ordering::Release);
      }
      present
    });
    // A known collection takes this enumeration's gate result, so one that
    // failed a probe transiently qualifies on the next enumeration.
    for (path, qualified) in found {
      self
        .endpoints
        .entry(path)
        .and_modify(|endpoint| endpoint.qualified = qualified)
        .or_insert_with(|| Endpoint {
          qualified,
          shared: Arc::new(Shared {
            control: Mutex::new(ReaderControl::default()),
            stop: AtomicBool::new(false),
          }),
        });
    }
    Ok(())
  }
}

impl Default for NzxtKrakenEliteHidProvider {
  fn default() -> Self {
    Self::new()
  }
}

impl ExternalSensorDeviceProvider for NzxtKrakenEliteHidProvider {
  fn sample(&mut self) -> Result<Vec<ExternalSensorDevice>, String> {
    let now =
      unbiased_now().ok_or_else(|| "QueryUnbiasedInterruptTime failed".to_string())?;
    self.refresh_endpoints(now)?;

    let mut devices = Vec::with_capacity(self.endpoints.len());
    for (path, endpoint) in &self.endpoints {
      let reading = if endpoint.qualified {
        let (start_reader, readings) = {
          let mut control = lock_unpoisoned(&endpoint.shared.control);
          (control.request(now), control.publishable(now))
        };
        if start_reader {
          spawn_reader(path.clone(), Arc::clone(&endpoint.shared));
        }
        readings.map_or(
          EndpointReading::AwaitingFreshReadings,
          EndpointReading::Published,
        )
      } else {
        EndpointReading::NotQualified
      };
      devices.push(rules::device(path, reading).map_err(|e| e.to_string())?);
    }
    Ok(devices)
  }
}

impl Drop for NzxtKrakenEliteHidProvider {
  fn drop(&mut self) {
    for endpoint in self.endpoints.values() {
      endpoint.shared.stop.store(true, Ordering::Release);
    }
  }
}

/// `QueryUnbiasedInterruptTime`, in 100 ns units, as a duration.
fn unbiased_now() -> Option<Duration> {
  let mut ticks = 0u64;
  // SAFETY: `ticks` is a valid, writable u64 for the call's duration.
  let ok = unsafe { QueryUnbiasedInterruptTime(&mut ticks) };
  ok.as_bool()
    .then(|| Duration::from_nanos(ticks.saturating_mul(100)))
}

/// An owned handle, closed on drop.
struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
  fn drop(&mut self) {
    // SAFETY: the handle was returned valid by `CreateFileW` or
    // `CreateEventW` and is closed only here.
    let _ = unsafe { CloseHandle(self.0) };
  }
}

/// A SetupDi device information set, destroyed on drop.
struct DeviceInfoSet(HDEVINFO);

impl Drop for DeviceInfoSet {
  fn drop(&mut self) {
    // SAFETY: the set was returned valid by `SetupDiGetClassDevsW`.
    let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
  }
}

/// Present HID interfaces whose identity is `1E71:300C`, with whether the
/// collection gate passed. Every other interface is skipped.
fn enumerate_collections() -> Result<BTreeMap<String, bool>, String> {
  // SAFETY: plain call with no arguments.
  let hid_guid: GUID = unsafe { HidD_GetHidGuid() };
  // SAFETY: the GUID outlives the call; null enumerator and no parent window.
  let set = unsafe {
    SetupDiGetClassDevsW(
      Some(&hid_guid),
      PCWSTR::null(),
      None,
      DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
    )
  }
  .map_err(|e| format!("SetupDiGetClassDevsW failed: {e}"))?;
  let set = DeviceInfoSet(set);

  let mut collections = BTreeMap::new();
  for index in 0.. {
    let mut interface = SP_DEVICE_INTERFACE_DATA {
      cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
      ..Default::default()
    };
    // SAFETY: `set` is valid and `interface` is initialized with its size.
    let result = unsafe {
      SetupDiEnumDeviceInterfaces(set.0, None, &hid_guid, index, &mut interface)
    };
    match result {
      Ok(()) => {}
      Err(e) if e.code() == ERROR_NO_MORE_ITEMS.to_hresult() => break,
      Err(e) => return Err(format!("SetupDiEnumDeviceInterfaces failed: {e}")),
    }
    let Some(path) = interface_path(&set, &interface) else {
      continue;
    };
    if let Some(qualified) = probe_collection(&path) {
      collections.insert(String::from_utf16_lossy(&path[..path.len() - 1]), qualified);
    }
  }
  Ok(collections)
}

/// The NUL-terminated device path of an enumerated interface.
fn interface_path(
  set: &DeviceInfoSet,
  interface: &SP_DEVICE_INTERFACE_DATA,
) -> Option<Vec<u16>> {
  let mut required = 0u32;
  // SAFETY: a size query with no output buffer; failure with
  // ERROR_INSUFFICIENT_BUFFER is expected and `required` is still written.
  let _ = unsafe {
    SetupDiGetDeviceInterfaceDetailW(set.0, interface, None, 0, Some(&mut required), None)
  };
  let header = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
  if (required as usize) < header {
    return None;
  }
  // A u32 buffer keeps the detail struct's alignment.
  let mut buffer = vec![0u32; (required as usize).div_ceil(4)];
  let detail = buffer
    .as_mut_ptr()
    .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
  // SAFETY: `buffer` is at least `required` bytes and aligned for the
  // struct, whose `cbSize` is the fixed header size, as the API requires.
  unsafe {
    (*detail).cbSize = header as u32;
    SetupDiGetDeviceInterfaceDetailW(
      set.0,
      interface,
      Some(detail),
      required,
      None,
      None,
    )
    .ok()?;
  }
  // SAFETY: the API wrote a NUL-terminated path starting at `DevicePath`
  // inside the `required` bytes of `buffer`.
  let path = unsafe {
    let start = std::ptr::addr_of!((*detail).DevicePath).cast::<u16>();
    let capacity = (required as usize - (start as usize - detail as usize)) / 2;
    let units = std::slice::from_raw_parts(start, capacity);
    let len = units.iter().position(|&unit| unit == 0)?;
    units[..=len].to_vec()
  };
  Some(path)
}

/// Applies the identity and collection gates on a zero-access handle.
/// `None` when the interface is not `1E71:300C` or cannot be probed;
/// otherwise whether its collection qualifies.
fn probe_collection(path: &[u16]) -> Option<bool> {
  // SAFETY: `path` is NUL-terminated and outlives the call. Zero access
  // opens no read or write path to the device.
  let handle = unsafe {
    CreateFileW(
      PCWSTR(path.as_ptr()),
      0,
      FILE_SHARE_READ | FILE_SHARE_WRITE,
      None,
      OPEN_EXISTING,
      FILE_FLAGS_AND_ATTRIBUTES(0),
      None,
    )
  }
  .ok()?;
  let handle = OwnedHandle(handle);

  let mut attributes = HIDD_ATTRIBUTES {
    Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32,
    ..Default::default()
  };
  // SAFETY: valid handle and a sized attributes struct.
  if unsafe { HidD_GetAttributes(handle.0, &mut attributes) } == 0 {
    return None;
  }
  if !rules::is_cooler_identity(attributes.VendorID, attributes.ProductID) {
    return None;
  }

  let mut preparsed = PHIDP_PREPARSED_DATA::default();
  // SAFETY: valid handle; the preparsed data is freed below.
  if unsafe { HidD_GetPreparsedData(handle.0, &mut preparsed) } == 0 {
    return Some(false);
  }
  let mut caps = HIDP_CAPS::default();
  // SAFETY: `preparsed` came from `HidD_GetPreparsedData` and is freed once.
  let status = unsafe { HidP_GetCaps(preparsed, &mut caps) };
  // SAFETY: as above.
  let _ = unsafe { HidD_FreePreparsedData(preparsed) };
  Some(
    status == HIDP_STATUS_SUCCESS
      && rules::is_status_collection(
        caps.UsagePage,
        caps.Usage,
        caps.InputReportByteLength,
      ),
  )
}

fn spawn_reader(path: String, shared: Arc<Shared>) {
  let spawned = std::thread::Builder::new()
    .name("nzxt-kraken-elite-hid".to_string())
    .spawn({
      let shared = Arc::clone(&shared);
      move || {
        let reason = read_until_closed(&path, &shared);
        let now = unbiased_now().unwrap_or_default();
        lock_unpoisoned(&shared.control).closed(reason, now);
      }
    });
  if let Err(e) = spawned {
    log_warn!(
      "Failed to start the Kraken Elite HID reader",
      "nzxt_kraken_elite_hid::spawn_reader",
      Some(e)
    );
    let now = unbiased_now().unwrap_or_default();
    lock_unpoisoned(&shared.control).closed(CloseReason::ReadFailed, now);
  }
}

/// Opens the collection and reads until the handle must close; returns why.
fn read_until_closed(path: &str, shared: &Shared) -> CloseReason {
  let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
  // SAFETY: `wide` is NUL-terminated and outlives the call. Read access
  // only, sharing read and write, as the spec's read procedure step 2.
  let Ok(handle) = (unsafe {
    CreateFileW(
      PCWSTR(wide.as_ptr()),
      GENERIC_READ.0,
      FILE_SHARE_READ | FILE_SHARE_WRITE,
      None,
      OPEN_EXISTING,
      FILE_FLAG_OVERLAPPED,
      None,
    )
  }) else {
    return CloseReason::OpenFailed;
  };
  let handle = OwnedHandle(handle);
  // SAFETY: an unnamed manual-reset event, initially non-signaled.
  let Ok(event) = (unsafe { CreateEventW(None, true, false, PCWSTR::null()) }) else {
    return CloseReason::ReadFailed;
  };
  let event = OwnedHandle(event);

  let Some(opened_at) = unbiased_now() else {
    return CloseReason::ReadFailed;
  };
  let mut session = ReadSession::new(opened_at);
  let mut buffer = [0u8; INPUT_REPORT_LENGTH];

  loop {
    let Some(issued) = unbiased_now() else {
      return CloseReason::ReadFailed;
    };
    if let Some(reason) = close_reason(shared, &session, issued) {
      return reason;
    }
    let mut overlapped = OVERLAPPED {
      hEvent: event.0,
      ..Default::default()
    };
    // SAFETY: `event` is a valid event handle.
    if unsafe { ResetEvent(event.0) }.is_err() {
      return CloseReason::ReadFailed;
    }
    // SAFETY: `buffer` and `overlapped` live until the read completes or its
    // cancellation is observed below, before either goes out of scope.
    let issued_result =
      unsafe { ReadFile(handle.0, Some(&mut buffer), None, Some(&mut overlapped)) };
    if let Err(e) = issued_result
      && e.code() != ERROR_IO_PENDING.to_hresult()
    {
      return CloseReason::ReadFailed;
    }

    if let Some(reason) = wait_for_completion(shared, &session, &event) {
      cancel_pending_read(&handle, &overlapped);
      return reason;
    }
    let Some(completed) = unbiased_now() else {
      return CloseReason::ReadFailed;
    };
    let mut transferred = 0u32;
    // SAFETY: the read completed (its event is signaled), so this does not
    // wait and `overlapped` is the read's own structure.
    if unsafe { GetOverlappedResult(handle.0, &overlapped, &mut transferred, false) }
      .is_err()
    {
      return CloseReason::ReadFailed;
    }
    let report = &buffer[..(transferred as usize).min(buffer.len())];
    if let Some(set) = session.accept(report, issued, completed) {
      lock_unpoisoned(&shared.control).store(set);
    }
  }
}

/// Waits for the pending read in slices. `None` once it completed; the
/// reason to close otherwise, with the read still pending.
fn wait_for_completion(
  shared: &Shared,
  session: &ReadSession,
  event: &OwnedHandle,
) -> Option<CloseReason> {
  loop {
    let Some(now) = unbiased_now() else {
      return Some(CloseReason::ReadFailed);
    };
    if let Some(reason) = close_reason(shared, session, now) {
      return Some(reason);
    }
    let slice = session.release_at().saturating_sub(now).min(MAX_WAIT_SLICE);
    let millis = u32::try_from(slice.as_millis()).unwrap_or(u32::MAX).max(1);
    // SAFETY: `event` is a valid event handle.
    let waited = unsafe { WaitForSingleObject(event.0, millis) };
    if waited == WAIT_OBJECT_0 {
      return None;
    }
    if waited != WAIT_TIMEOUT {
      return Some(CloseReason::ReadFailed);
    }
  }
}

fn close_reason(
  shared: &Shared,
  session: &ReadSession,
  now: Duration,
) -> Option<CloseReason> {
  if shared.stop.load(Ordering::Acquire) {
    return Some(CloseReason::NotRequested);
  }
  lock_unpoisoned(&shared.control).close_reason(session, now)
}

/// Cancels the pending read and waits until the cancellation is observed,
/// so the buffer and `OVERLAPPED` stay valid for as long as the driver may
/// write them.
fn cancel_pending_read(handle: &OwnedHandle, overlapped: &OVERLAPPED) {
  // SAFETY: `overlapped` is the pending read's structure on this handle.
  let _ = unsafe { CancelIoEx(handle.0, Some(overlapped as *const OVERLAPPED)) };
  let mut transferred = 0u32;
  // SAFETY: waits for the cancelled (or completed) read to finish.
  let _ = unsafe { GetOverlappedResult(handle.0, overlapped, &mut transferred, true) };
}
