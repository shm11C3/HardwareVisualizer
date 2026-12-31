/*
Inspired by macmon (MIT): https://github.com/vladkens/macmon
Referenced for IOReport sampling and frequency-weighted GPU usage calculation.
No code copied; independently reimplemented from the same Apple APIs (private/unstable).

Copyright (c) 2024 vladkens
Licensed under the MIT License. See THIRD_PARTY_NOTICES.md for the full text.
*/

use std::{
  collections::HashSet,
  ptr::{null, null_mut},
  time::Instant,
};

use core_foundation::{
  array::{CFArrayGetCount, CFArrayGetValueAtIndex, CFArrayRef},
  base::{CFRelease, CFTypeID, CFTypeRef, TCFType},
  dictionary::{
    CFDictionaryCreateMutableCopy, CFDictionaryGetCount, CFDictionaryGetValue,
    CFDictionaryRef, CFMutableDictionaryRef,
  },
  string::CFString,
};

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
  fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
  fn CFArrayGetTypeID() -> CFTypeID;
  fn CFDictionaryGetTypeID() -> CFTypeID;
}

use crate::models::PowerDraw;
use crate::providers::cpu_clock::fastest_core_mhz;

const GPU_STATS: &str = "GPU Stats";
const GPU_PERFORMANCE_STATES: &str = "GPU Performance States";
const CPU_STATS: &str = "CPU Stats";
/// The clock of each core cluster, in the `ECPM` and `PCPM` channels. The
/// channels of the single cores in
/// `CPU Core Performance States` do not show the lower limit of a cluster with
/// several busy cores: on an M4 they stayed at 4464 MHz while a timed loop ran
/// at 3934 MHz and the cluster reported 3936 MHz (#3313).
const CPU_COMPLEX_PERFORMANCE_STATES: &str = "CPU Complex Performance States";

pub type WithError<T> = Result<T, Box<dyn std::error::Error>>;
pub type CVoidRef = *const std::ffi::c_void;

#[repr(C)]
pub struct IOReportSubscription {
  _priv: [u8; 0],
}
pub type IOReportSubscriptionRef = *const IOReportSubscription;

#[allow(dead_code)]
#[link(name = "IOReport", kind = "dylib")]
unsafe extern "C" {
  fn IOReportCopyChannelsInGroup(
    group: core_foundation::string::CFStringRef,
    subgroup: core_foundation::string::CFStringRef,
    a: u64,
    b: u64,
    c: u64,
  ) -> CFDictionaryRef;

  fn IOReportMergeChannels(a: CFDictionaryRef, b: CFDictionaryRef, nil: CFTypeRef);

  fn IOReportCreateSubscription(
    a: CVoidRef,
    chan: CFMutableDictionaryRef,
    out: *mut CFMutableDictionaryRef,
    d: u64,
    e: CFTypeRef,
  ) -> IOReportSubscriptionRef;

  fn IOReportCreateSamples(
    subs: IOReportSubscriptionRef,
    chan: CFMutableDictionaryRef,
    nil: CFTypeRef,
  ) -> CFDictionaryRef;

  fn IOReportCreateSamplesDelta(
    a: CFDictionaryRef,
    b: CFDictionaryRef,
    nil: CFTypeRef,
  ) -> CFDictionaryRef;

  fn IOReportChannelGetGroup(
    item: CFDictionaryRef,
  ) -> core_foundation::string::CFStringRef;
  fn IOReportChannelGetSubGroup(
    item: CFDictionaryRef,
  ) -> core_foundation::string::CFStringRef;
  fn IOReportChannelGetChannelName(
    item: CFDictionaryRef,
  ) -> core_foundation::string::CFStringRef;
  fn IOReportChannelGetUnitLabel(
    item: CFDictionaryRef,
  ) -> core_foundation::string::CFStringRef;
  fn IOReportSimpleGetIntegerValue(item: CFDictionaryRef, scale: i32) -> i64;

  fn IOReportStateGetCount(item: CFDictionaryRef) -> i32;
  fn IOReportStateGetNameForIndex(
    item: CFDictionaryRef,
    idx: i32,
  ) -> core_foundation::string::CFStringRef;
  fn IOReportStateGetResidency(item: CFDictionaryRef, idx: i32) -> i64;
}

fn dict_get(dict: CFDictionaryRef, key: &str) -> Option<CFTypeRef> {
  let k = CFString::new(key);
  unsafe {
    let v = CFDictionaryGetValue(dict, k.as_concrete_TypeRef() as _);
    if v.is_null() { None } else { Some(v) }
  }
}

fn dict_get_array(dict: CFDictionaryRef, key: &str) -> Option<CFArrayRef> {
  let v = dict_get(dict, key)?;
  if unsafe { CFGetTypeID(v) == CFArrayGetTypeID() } {
    Some(v as CFArrayRef)
  } else {
    None
  }
}

fn array_get_dict(arr: CFArrayRef, index: isize) -> Option<CFDictionaryRef> {
  let item = unsafe { CFArrayGetValueAtIndex(arr, index) } as CFTypeRef;
  if !item.is_null() && unsafe { CFGetTypeID(item) == CFDictionaryGetTypeID() } {
    Some(item as CFDictionaryRef)
  } else {
    None
  }
}

fn cfstr_to_string(s: core_foundation::string::CFStringRef) -> String {
  if s.is_null() {
    return String::new();
  }
  unsafe { CFString::wrap_under_get_rule(s).to_string() }
}

fn get_group(item: CFDictionaryRef) -> String {
  cfstr_to_string(unsafe { IOReportChannelGetGroup(item) })
}
fn get_subgroup(item: CFDictionaryRef) -> String {
  cfstr_to_string(unsafe { IOReportChannelGetSubGroup(item) })
}
fn get_channel(item: CFDictionaryRef) -> String {
  cfstr_to_string(unsafe { IOReportChannelGetChannelName(item) })
}

fn get_residencies(item: CFDictionaryRef) -> Vec<(String, i64)> {
  let count = unsafe { IOReportStateGetCount(item) };
  let mut out = Vec::with_capacity(count.max(0) as usize);
  for i in 0..count {
    let name = cfstr_to_string(unsafe { IOReportStateGetNameForIndex(item, i) });
    let val = unsafe { IOReportStateGetResidency(item, i) };
    out.push((name, val));
  }
  out
}

fn copy_channels(group: &str, subgroup: Option<&str>) -> Option<CFDictionaryRef> {
  let g = CFString::new(group);
  let sg = subgroup.map(CFString::new);
  unsafe {
    let raw = IOReportCopyChannelsInGroup(
      g.as_concrete_TypeRef(),
      sg.as_ref()
        .map_or(null(), |value| value.as_concrete_TypeRef()),
      0,
      0,
      0,
    );
    if raw.is_null() { None } else { Some(raw) }
  }
}

fn build_channels() -> WithError<CFMutableDictionaryRef> {
  let mut groups = vec![copy_channels(GPU_STATS, Some(GPU_PERFORMANCE_STATES))];
  if cfg!(target_arch = "aarch64") {
    groups.push(copy_channels("Energy Model", None));
    groups.push(copy_channels(
      CPU_STATS,
      Some(CPU_COMPLEX_PERFORMANCE_STATES),
    ));
  }
  let mut groups = groups.into_iter().flatten();
  let base = groups
    .next()
    .ok_or("IOReport channel groups are unavailable")?;

  unsafe {
    let size = CFDictionaryGetCount(base);
    let chan = CFDictionaryCreateMutableCopy(
      core_foundation::base::kCFAllocatorDefault,
      size,
      base,
    );
    CFRelease(base as _);
    if chan.is_null() {
      for extra in groups {
        CFRelease(extra as _);
      }
      return Err("CFDictionaryCreateMutableCopy returned null".into());
    }

    for extra in groups {
      IOReportMergeChannels(chan as _, extra, null());
      CFRelease(extra as _);
    }

    // Treat as failure if IOReportChannels is missing.
    if dict_get(chan as _, "IOReportChannels").is_none() {
      CFRelease(chan as _);
      return Err("channel dict has no IOReportChannels".into());
    }

    Ok(chan)
  }
}

fn create_subscription(
  chan: CFMutableDictionaryRef,
) -> WithError<IOReportSubscriptionRef> {
  unsafe {
    let mut out: CFMutableDictionaryRef = null_mut();
    let subs = IOReportCreateSubscription(null(), chan, &mut out, 0, null());
    // `IOReportCreateSubscription` retains any subscribed-channels dictionary
    // written to `out`. Release it so it does not leak.
    if !out.is_null() {
      CFRelease(out as _);
    }
    if subs.is_null() {
      return Err("IOReportCreateSubscription failed".into());
    }

    Ok(subs)
  }
}

pub struct GpuUsageIOReport {
  subs: IOReportSubscriptionRef,
  chan: CFMutableDictionaryRef,
  prev: Option<(CFDictionaryRef, Instant)>,
  energy: EnergyCounters,
  /// GPU DVFS frequencies for active P-states (P1, P2, …, PN) in MHz.
  /// Empty if the frequency table could not be read from PMGR.
  gpu_freqs: Vec<u32>,
  cpu_clocks: CpuClockTables,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct IOReportSample {
  pub gpu_usage: Option<f32>,
  pub power: PowerDraw,
  /// The clock of the fastest core cluster, averaged over its active time
  /// since the previous sample. The cores of a cluster share one clock.
  pub cpu_fastest_core_clock_mhz: Option<u32>,
}

impl GpuUsageIOReport {
  pub fn new() -> WithError<Self> {
    let chan = build_channels()?;
    let subs = match create_subscription(chan) {
      Ok(subs) => subs,
      Err(err) => {
        unsafe { CFRelease(chan as _) };
        return Err(err);
      }
    };

    // Read the GPU frequency table from the PMGR IOKit node.
    // The first entry (index 0) is the OFF/idle state — skip it so that
    // gpu_freqs[0] = P1 frequency, gpu_freqs[1] = P2 frequency, etc.
    let gpu_freqs = super::iokit_info::read_gpu_dvfs_freqs_mhz()
      .map(|f| {
        if f.len() > 1 {
          f[1..].to_vec()
        } else {
          Vec::new()
        }
      })
      .unwrap_or_default();

    Ok(Self {
      subs,
      chan,
      prev: None,
      energy: EnergyCounters::default(),
      gpu_freqs,
      cpu_clocks: CpuClockTables::read(),
    })
  }

  fn raw_sample(&self) -> WithError<(CFDictionaryRef, Instant)> {
    let sample = unsafe { IOReportCreateSamples(self.subs, self.chan, null()) };
    if sample.is_null() {
      return Err("IOReportCreateSamples returned null".into());
    }
    Ok((sample, Instant::now()))
  }

  /// Returns usage for the interval since the previous call (keeps prev, delta-based).
  pub fn sample(&mut self) -> WithError<IOReportSample> {
    // Put back only when the interval was read. After a failure nothing says
    // whether the counters kept moving.
    let mut energy = std::mem::take(&mut self.energy);

    // Initialize prev if needed. A null sample (transient IOReport failure,
    // e.g. the GPU is power-gated) is surfaced as an error rather than stored.
    let Some(prev) = self.prev.take() else {
      self.prev = Some(self.raw_sample()?);
      return Ok(IOReportSample::default());
    };

    // Next sample. If it fails, release `prev` and reset state so the next
    // call re-initialises, rather than feeding a null pointer to
    // IOReportCreateSamplesDelta / CFRelease (both crash on null).
    let next = match self.raw_sample() {
      Ok(next) => next,
      Err(e) => {
        unsafe { CFRelease(prev.0 as _) };
        return Err(e);
      }
    };

    // Build delta (difference). Both inputs are guaranteed non-null here.
    let delta = unsafe { IOReportCreateSamplesDelta(prev.0, next.0, null()) };
    unsafe { CFRelease(prev.0 as _) };

    // Keep the latest sample for the next call.
    self.prev = Some(next);

    if delta.is_null() {
      return Err("IOReportCreateSamplesDelta returned null".into());
    }

    // Compute usage, then release `delta` on every path (success or error) so
    // a failed computation does not leak a CF dictionary on each sample tick.
    let elapsed = next.1.duration_since(prev.1).as_secs_f64();
    let gpu_usage = compute_gpu_usage_from_delta(delta, &self.gpu_freqs).ok();
    let power = energy.power(&energy_channels(delta), elapsed);
    self.energy = energy;
    let cpu_fastest_core_clock_mhz =
      compute_cpu_clock_from_delta(delta, &self.cpu_clocks);
    unsafe { CFRelease(delta as _) };
    Ok(IOReportSample {
      gpu_usage,
      power,
      cpu_fastest_core_clock_mhz,
    })
  }
}

impl Drop for GpuUsageIOReport {
  fn drop(&mut self) {
    unsafe {
      if let Some((s, _)) = self.prev.take() {
        CFRelease(s as _);
      }
      CFRelease(self.chan as _);
      CFRelease(self.subs as _);
    }
  }
}

fn unit_joule_multiplier(unit: &str) -> Option<f64> {
  match unit.trim() {
    "J" => Some(1.0),
    "mJ" => Some(1e-3),
    "uJ" | "µJ" | "μJ" => Some(1e-6),
    "nJ" => Some(1e-9),
    _ => None,
  }
}

fn power_from_delta(delta: i64, unit: &str, elapsed_seconds: f64) -> Option<f32> {
  if delta < 0 || !elapsed_seconds.is_finite() || elapsed_seconds <= 0.0 {
    return None;
  }
  let watts = delta as f64 * unit_joule_multiplier(unit)? / elapsed_seconds;
  if !watts.is_finite() || watts > 2000.0 {
    return None;
  }
  Some(((watts * 10.0).round() / 10.0) as f32)
}

fn derive_package_power(
  cpu: Option<f32>,
  gpu: Option<f32>,
  ane: Option<f32>,
) -> Option<f32> {
  Some((((cpu? + gpu? + ane?) * 10.0).round()) / 10.0)
}

fn energy_channels(delta: CFDictionaryRef) -> Vec<EnergyChannel> {
  let mut channels = Vec::new();
  let Some(arr) = dict_get_array(delta, "IOReportChannels") else {
    return channels;
  };
  for i in 0..unsafe { CFArrayGetCount(arr) } {
    let Some(item) = array_get_dict(arr, i) else {
      continue;
    };
    if get_group(item) != "Energy Model" {
      continue;
    }
    let name = get_channel(item);
    if name != "CPU Energy" && name != "GPU Energy" && name != "GPU" && !is_ane(&name) {
      continue;
    }
    channels.push(EnergyChannel {
      name,
      delta: unsafe { IOReportSimpleGetIntegerValue(item, 0) },
      unit: cfstr_to_string(unsafe { IOReportChannelGetUnitLabel(item) }),
    });
  }
  channels
}

/// One "Energy Model" channel and how far its counter moved.
struct EnergyChannel {
  name: String,
  delta: i64,
  unit: String,
}

fn is_ane(channel: &str) -> bool {
  channel.starts_with("ANE") && !channel.contains("SRAM")
}

/// Converts the energy counters to watts.
///
/// macOS 27 can list these counters without updating them (#3323). A running
/// CPU always uses energy, so a CPU counter that did not move shows this
/// state. No counter that stood still in the same interval is then a reading,
/// while one that moved, as `GPU Energy` does on an M4, still is.
///
/// A counter that moves again brings the energy of the whole standstill at
/// once, which one interval would turn into hundreds of watts. So a counter is
/// a reading only if it was also up to date at the start of the interval, and
/// the first interval has none.
#[derive(Default)]
struct EnergyCounters {
  /// The channels that were up to date at the end of the last interval.
  up_to_date: HashSet<String>,
}

impl EnergyCounters {
  fn power(&mut self, channels: &[EnergyChannel], elapsed_seconds: f64) -> PowerDraw {
    let stalled = channels
      .iter()
      .any(|channel| channel.name == "CPU Energy" && channel.delta == 0);
    let up_to_date = channels
      .iter()
      .filter(|channel| !stalled || channel.delta != 0)
      .map(|channel| channel.name.clone())
      .collect();
    let before = std::mem::replace(&mut self.up_to_date, up_to_date);

    let mut power = PowerDraw::default();
    let mut gpu_energy = None;
    let mut gpu_fallback = None;
    let mut ane_total = None;
    for channel in channels {
      let watts =
        if before.contains(&channel.name) && self.up_to_date.contains(&channel.name) {
          power_from_delta(channel.delta, &channel.unit, elapsed_seconds)
        } else {
          None
        };
      match channel.name.as_str() {
        "CPU Energy" => power.cpu_watts = watts,
        "GPU Energy" => gpu_energy = Some(watts),
        "GPU" => gpu_fallback = watts,
        name if is_ane(name) => {
          if let Some(watts) = watts {
            ane_total = Some(ane_total.unwrap_or(0.0) + watts);
          }
        }
        _ => {}
      }
    }
    power.gpu_watts = gpu_energy.unwrap_or(gpu_fallback);
    power.ane_watts = ane_total.map(|watts| (watts * 10.0_f32).round() / 10.0_f32);
    power.package_watts =
      derive_package_power(power.cpu_watts, power.gpu_watts, power.ane_watts);
    power
  }
}

/// Compute GPU usage from the GPUPH channel in the IOReport delta.
///
/// When a GPU frequency table is available, the usage is computed as:
///   `(avg_active_freq × active_ratio) / max_freq`
/// This weights lower P-states (e.g. P1 at minimum frequency for display
/// compositing) proportionally less than higher P-states, matching the
/// approach used by macmon.
///
/// Without frequencies, falls back to simple active-time ratio.
fn compute_gpu_usage_from_delta(
  delta: CFDictionaryRef,
  gpu_freqs: &[u32],
) -> WithError<f32> {
  let arr = dict_get_array(delta, "IOReportChannels")
    .ok_or("delta has no IOReportChannels array")?;

  let n = unsafe { CFArrayGetCount(arr) };
  for i in 0..n {
    let Some(item) = array_get_dict(arr, i) else {
      continue;
    };

    if get_group(item) != GPU_STATS {
      continue;
    }
    if get_subgroup(item) != GPU_PERFORMANCE_STATES {
      continue;
    }
    if get_channel(item) != "GPUPH" {
      continue;
    }

    let resid = get_residencies(item);
    if resid.is_empty() {
      return Ok(0.0);
    }

    if gpu_freqs.is_empty() {
      return compute_usage_unweighted(&resid);
    }
    return compute_usage_freq_weighted(&resid, gpu_freqs);
  }

  Err("GPU Performance States channel not found".into())
}

/// Frequency-weighted GPU usage (matches macmon's approach).
///
/// Formula: `usage = (avg_active_freq × active_ratio) / max_freq`
/// where `avg_active_freq` is the time-weighted average of active P-state
/// frequencies, and `active_ratio` is the fraction of total time spent
/// in any active state.
fn compute_usage_freq_weighted(resid: &[(String, i64)], freqs: &[u32]) -> WithError<f32> {
  // Find the first active (non-idle) state index.
  let offset = resid
    .iter()
    .position(|(name, _)| !is_idle_state(name))
    .ok_or("no active P-states found")?;

  let total: f64 = resid.iter().map(|(_, v)| *v as f64).sum();
  if total <= 0.0 {
    return Ok(0.0);
  }

  // Only consider P-states that have a matching frequency entry so that
  // active and avg_freq are computed over the same set of states.
  let count = freqs.len().min(resid.len() - offset);
  let mut active = 0.0_f64;
  let mut weighted_freq = 0.0_f64;
  for i in 0..count {
    let r = resid[i + offset].1 as f64;
    active += r;
    weighted_freq += r * freqs[i] as f64;
  }

  if active <= 0.0 {
    return Ok(0.0);
  }

  let avg_freq = weighted_freq / active;
  let active_ratio = active / total;
  let min_freq = *freqs.first().unwrap_or(&1) as f64;
  let max_freq = *freqs.last().unwrap_or(&1) as f64;
  if max_freq <= 0.0 {
    return Ok(0.0);
  }

  let usage = (avg_freq.max(min_freq) * active_ratio) / max_freq;
  Ok((usage as f32).clamp(0.0, 1.0))
}

/// Simple unweighted fallback: fraction of time in any active P-state.
fn compute_usage_unweighted(resid: &[(String, i64)]) -> WithError<f32> {
  let mut total: i64 = 0;
  let mut idle: i64 = 0;
  for (name, v) in resid {
    if *v <= 0 {
      continue;
    }
    total += *v;
    if is_idle_state(name) {
      idle += *v;
    }
  }
  if total <= 0 {
    return Ok(0.0);
  }
  let usage = ((total - idle) as f32) / (total as f32);
  Ok(usage.clamp(0.0, 1.0))
}

/// The clock of each performance state in MHz, slowest first, for each kind of
/// core. A table that could not be read is empty.
#[derive(Default)]
struct CpuClockTables {
  efficiency: Vec<f64>,
  performance: Vec<f64>,
}

impl CpuClockTables {
  fn read() -> Self {
    let table = |property| {
      super::iokit_info::read_pmgr_dvfs_table(property)
        .map(|raw| cpu_clocks_mhz(&raw))
        .unwrap_or_default()
    };
    Self {
      efficiency: table("voltage-states1-sram"),
      performance: table("voltage-states5-sram"),
    }
  }

  /// The table for one cluster, from its channel name such as `ECPM`, which a
  /// chip with several clusters or dies extends with their numbers.
  fn for_channel(&self, channel: &str) -> Option<&[f64]> {
    if channel.contains("ECPM") {
      Some(&self.efficiency)
    } else if channel.contains("PCPM") {
      Some(&self.performance)
    } else {
      None
    }
  }
}

/// Convert a raw table to MHz. Older chips list Hz and newer ones kHz; no CPU
/// clock reaches 100 GHz in kHz or stays below 100 MHz in Hz, so the size of
/// the value tells the unit.
fn cpu_clocks_mhz(raw: &[u32]) -> Vec<f64> {
  raw
    .iter()
    .map(|&clock| {
      let per_mhz = if clock >= 100_000_000 { 1e6 } else { 1e3 };
      f64::from(clock) / per_mhz
    })
    .collect()
}

fn compute_cpu_clock_from_delta(
  delta: CFDictionaryRef,
  tables: &CpuClockTables,
) -> Option<u32> {
  let arr = dict_get_array(delta, "IOReportChannels")?;
  let mut clusters = Vec::new();
  for i in 0..unsafe { CFArrayGetCount(arr) } {
    let Some(item) = array_get_dict(arr, i) else {
      continue;
    };
    if get_group(item) == CPU_STATS
      && get_subgroup(item) == CPU_COMPLEX_PERFORMANCE_STATES
    {
      clusters.push((get_channel(item), get_residencies(item)));
    }
  }
  fastest_cluster_clock_mhz(&clusters, tables)
}

/// The clock of the fastest cluster that ran during the interval.
///
/// One cluster that no table fits leaves the whole CPU without a clock: that
/// cluster may be the fastest one, and the others would then pass for it. The
/// `ECPU` and `PCPU` channels beside the clusters sum up the cores and miss
/// the limit under load as the core channels do, so they are left out.
fn fastest_cluster_clock_mhz(
  clusters: &[(String, Vec<(String, i64)>)],
  tables: &CpuClockTables,
) -> Option<u32> {
  let clocks = clusters
    .iter()
    .filter(|(channel, _)| !channel.contains("ECPU") && !channel.contains("PCPU"))
    .map(|(channel, residencies)| {
      active_cluster_clock_mhz(residencies, tables.for_channel(channel)?)
    })
    .collect::<Option<Vec<_>>>()?;
  fastest_core_mhz(clocks)
}

/// The average clock of one cluster over the time it was active, 0 when it never
/// was. `None` when `table` does not list exactly the active states.
fn active_cluster_clock_mhz(residencies: &[(String, i64)], table: &[f64]) -> Option<f64> {
  let active: Vec<f64> = residencies
    .iter()
    .filter(|(name, _)| !is_idle_state(name))
    .map(|&(_, residency)| residency.max(0) as f64)
    .collect();
  if active.is_empty() || active.len() != table.len() {
    return None;
  }
  let total: f64 = active.iter().sum();
  if total <= 0.0 {
    return Some(0.0);
  }
  let weighted: f64 = active.iter().zip(table).map(|(time, mhz)| time * mhz).sum();
  Some(weighted / total)
}

fn is_idle_state(name: &str) -> bool {
  let n = name.trim().to_ascii_lowercase();

  if n == "off" {
    return true;
  }

  if n == "idle" || n.contains("idle") {
    return true;
  }

  if n == "down" {
    return true;
  }

  false
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn converts_reported_energy_units_to_watts() {
    assert_eq!(power_from_delta(1250, "mJ", 0.5), Some(2.5));
    assert_eq!(power_from_delta(2_500_000, "uJ", 1.0), Some(2.5));
    assert_eq!(power_from_delta(2_500_000_000, "nJ", 1.0), Some(2.5));
  }

  #[test]
  fn rejects_unknown_units_and_implausible_deltas() {
    assert_eq!(power_from_delta(1, "kJ", 1.0), None);
    assert_eq!(power_from_delta(-1, "mJ", 1.0), None);
    assert_eq!(power_from_delta(2_001_000, "mJ", 1.0), None);
  }

  #[test]
  fn package_requires_every_component() {
    assert_eq!(
      derive_package_power(Some(10.0), Some(2.0), Some(0.3)),
      Some(12.3)
    );
    assert_eq!(derive_package_power(Some(10.0), Some(2.0), None), None);
  }

  fn energy(name: &str, delta: i64, unit: &str) -> EnergyChannel {
    EnergyChannel {
      name: name.to_owned(),
      delta,
      unit: unit.to_owned(),
    }
  }

  /// The power of the last interval, after the ones before it.
  fn last_power(intervals: &[&[EnergyChannel]], elapsed_seconds: f64) -> PowerDraw {
    let mut counters = EnergyCounters::default();
    intervals
      .iter()
      .map(|channels| counters.power(channels, elapsed_seconds))
      .last()
      .unwrap()
  }

  /// Deltas over about 2 s with all cores busy on an M4 with macOS 27.3.
  fn stalled_m4() -> [EnergyChannel; 4] {
    [
      energy("CPU Energy", 0, "mJ"),
      energy("ANE", 0, "mJ"),
      energy("GPU", 0, "mJ"),
      energy("GPU Energy", 1_223_595_415, "nJ"),
    ]
  }

  /// Synthetic: the counters of `stalled_m4` while macOS updates them.
  fn moving(cpu_mj: i64) -> [EnergyChannel; 4] {
    [
      energy("CPU Energy", cpu_mj, "mJ"),
      energy("ANE", 200, "mJ"),
      energy("GPU", 1_200, "mJ"),
      energy("GPU Energy", 1_200_000_000, "nJ"),
    ]
  }

  const M4_GPU_ONLY: PowerDraw = PowerDraw {
    cpu_watts: None,
    gpu_watts: Some(0.6),
    ane_watts: None,
    package_watts: None,
  };

  #[test]
  fn energy_counters_that_stand_still_are_no_reading() {
    assert_eq!(
      last_power(&[&moving(3_000), &stalled_m4()], 2.0),
      M4_GPU_ONLY
    );
  }

  /// The first step after a standstill carries the energy of all of it: an M4
  /// with macOS 27.3 showed 768.6 W for one second.
  #[test]
  fn energy_that_built_up_during_a_standstill_is_no_reading() {
    let catch_up = moving(1_537_200);
    assert_eq!(last_power(&[&stalled_m4(), &catch_up], 2.0), M4_GPU_ONLY);
    assert_eq!(
      last_power(&[&stalled_m4(), &catch_up, &moving(3_000)], 2.0),
      PowerDraw {
        cpu_watts: Some(1.5),
        gpu_watts: Some(0.6),
        ane_watts: Some(0.1),
        package_watts: Some(2.2),
      }
    );
  }

  /// The counters may have stood still since before the first sample.
  #[test]
  fn the_first_interval_is_no_reading() {
    assert_eq!(last_power(&[&moving(1_537_200)], 2.0), PowerDraw::default());
  }

  #[test]
  fn an_idle_gpu_and_ane_use_no_power_while_the_cpu_counter_moves() {
    let channels = [
      energy("CPU Energy", 1_500, "mJ"),
      energy("ANE", 0, "mJ"),
      energy("GPU Energy", 0, "nJ"),
    ];
    assert_eq!(
      last_power(&[&channels, &channels], 1.0),
      PowerDraw {
        cpu_watts: Some(1.5),
        gpu_watts: Some(0.0),
        ane_watts: Some(0.0),
        package_watts: Some(1.5),
      }
    );
  }

  // ── is_idle_state ──

  #[test]
  fn is_idle_state_classification() {
    // Idle states (OFF observed on M4; IDLE/DOWN on M2/M3 Max per macmon)
    for name in [
      "OFF", "off", "IDLE", "idle", "IDLE_OFF", "DOWN", "down", "  OFF  ",
    ] {
      assert!(is_idle_state(name), "{name:?} should be idle");
    }
    // Active P-states
    for name in ["P1", "P15", "PERF"] {
      assert!(!is_idle_state(name), "{name:?} should not be idle");
    }
  }

  // ── compute_usage_unweighted ──

  #[test]
  fn unweighted_all_off() {
    let resid = vec![("OFF".into(), 1000i64)];
    let usage = compute_usage_unweighted(&resid).unwrap();
    assert_eq!(usage, 0.0);
  }

  #[test]
  fn unweighted_all_active() {
    let resid = vec![("OFF".into(), 0i64), ("P1".into(), 1000)];
    let usage = compute_usage_unweighted(&resid).unwrap();
    assert!((usage - 1.0).abs() < 1e-6);
  }

  #[test]
  fn unweighted_half_active() {
    let resid = vec![("OFF".into(), 500i64), ("P1".into(), 500)];
    let usage = compute_usage_unweighted(&resid).unwrap();
    assert!((usage - 0.5).abs() < 1e-6);
  }

  #[test]
  fn unweighted_empty_returns_zero() {
    let resid: Vec<(String, i64)> = vec![];
    let usage = compute_usage_unweighted(&resid).unwrap();
    assert_eq!(usage, 0.0);
  }

  // ── compute_usage_freq_weighted ──

  fn m4_resid(off: i64, p1: i64, p2: i64, p3: i64) -> Vec<(String, i64)> {
    vec![
      ("OFF".into(), off),
      ("P1".into(), p1),
      ("P2".into(), p2),
      ("P3".into(), p3),
    ]
  }

  // Frequencies in MHz: P1=396, P2=720, P3=1398
  fn m4_freqs() -> Vec<u32> {
    vec![396, 720, 1398]
  }

  #[test]
  fn freq_weighted_all_off() {
    let resid = m4_resid(1000, 0, 0, 0);
    let usage = compute_usage_freq_weighted(&resid, &m4_freqs()).unwrap();
    assert_eq!(usage, 0.0);
  }

  #[test]
  fn freq_weighted_all_p1() {
    // 100% active at P1 (396 MHz), max = 1398 MHz
    // usage = (396 * 1.0) / 1398 ≈ 0.283
    let resid = m4_resid(0, 1000, 0, 0);
    let usage = compute_usage_freq_weighted(&resid, &m4_freqs()).unwrap();
    assert!((usage - 396.0 / 1398.0).abs() < 0.01);
  }

  #[test]
  fn freq_weighted_all_max() {
    // 100% active at P3 (1398 MHz) → usage = 1.0
    let resid = m4_resid(0, 0, 0, 1000);
    let usage = compute_usage_freq_weighted(&resid, &m4_freqs()).unwrap();
    assert!((usage - 1.0).abs() < 0.01);
  }

  #[test]
  fn freq_weighted_half_off_half_p1() {
    // 50% active at P1 (396 MHz)
    // usage = (396 * 0.5) / 1398 ≈ 0.142
    let resid = m4_resid(500, 500, 0, 0);
    let usage = compute_usage_freq_weighted(&resid, &m4_freqs()).unwrap();
    let expected = (396.0 * 0.5) / 1398.0;
    assert!((usage - expected as f32).abs() < 0.01);
  }

  #[test]
  fn freq_weighted_realistic_idle_desktop() {
    // Typical idle: OFF=10M, P1=13M, P2=0.5M, P3=0.5M
    let resid = m4_resid(10_000_000, 13_000_000, 500_000, 500_000);
    let usage = compute_usage_freq_weighted(&resid, &m4_freqs()).unwrap();
    // Should be in the 10-20% range, not 50-60%
    assert!(usage > 0.05 && usage < 0.25, "usage={usage}");
  }

  #[test]
  fn freq_weighted_empty_freqs_returns_zero() {
    let resid = m4_resid(500, 500, 0, 0);
    let usage = compute_usage_freq_weighted(&resid, &[]).unwrap();
    assert_eq!(usage, 0.0);
  }

  #[test]
  fn freq_weighted_result_never_exceeds_one() {
    // Two active states but only one freq entry → matched count is 1.
    // P1 freq (2000) > max_freq (2000), active_ratio = 0.5 (P2 unmatched).
    // raw = 2000 * 0.5 / 2000 = 0.5, so clamp doesn't fire here but
    // the contract (usage ≤ 1.0) still holds.
    let resid = vec![("OFF".into(), 0i64), ("P1".into(), 500), ("P2".into(), 500)];
    let freqs = vec![2000];
    let usage = compute_usage_freq_weighted(&resid, &freqs).unwrap();
    assert!(usage <= 1.0, "usage={usage}");
  }

  // ── CPU clock ──

  fn cluster(channel: &str, residencies: [i64; 4]) -> (String, Vec<(String, i64)>) {
    let states = ["IDLE", "DOWN", "V0P1", "V1P0"];
    (
      channel.to_owned(),
      states
        .into_iter()
        .map(String::from)
        .zip(residencies)
        .collect(),
    )
  }

  fn clock_tables() -> CpuClockTables {
    CpuClockTables {
      efficiency: vec![600.0, 2_000.0],
      performance: vec![1_000.0, 3_000.0],
    }
  }

  #[test]
  fn cpu_clock_tables_are_read_in_hz_and_in_khz() {
    assert_eq!(
      cpu_clocks_mhz(&[600_000_000, 3_204_000_000]),
      [600.0, 3_204.0]
    );
    assert_eq!(cpu_clocks_mhz(&[1_020_000, 4_512_000]), [1_020.0, 4_512.0]);
  }

  #[test]
  fn cpu_clock_is_the_fastest_cluster_over_its_active_time() {
    let clusters = [
      cluster("ECPM", [0, 0, 0, 100]),
      cluster("PCPM", [900, 0, 25, 75]),
      cluster("PCPM1", [500, 500, 0, 0]),
    ];
    assert_eq!(
      fastest_cluster_clock_mhz(&clusters, &clock_tables()),
      Some(2_500)
    );
  }

  /// The four channels of an M4, with several busy cores.
  #[test]
  fn the_core_totals_beside_the_clusters_do_not_count() {
    let clusters = [
      cluster("ECPU", [0, 0, 0, 100]),
      cluster("ECPM", [0, 0, 0, 100]),
      cluster("PCPU", [0, 0, 0, 100]),
      cluster("PCPM", [0, 0, 25, 75]),
    ];
    assert_eq!(
      fastest_cluster_clock_mhz(&clusters, &clock_tables()),
      Some(2_500)
    );
  }

  #[test]
  fn a_cluster_no_table_fits_leaves_the_cpu_without_a_clock() {
    let efficiency = cluster("ECPM", [0, 0, 0, 100]);
    let unknown = [efficiency.clone(), cluster("XCPM", [0, 0, 0, 100])];
    assert_eq!(fastest_cluster_clock_mhz(&unknown, &clock_tables()), None);

    let other_length = [efficiency, cluster("PCPM", [0, 0, 0, 100])];
    let tables = CpuClockTables {
      performance: vec![1_000.0, 2_000.0, 3_000.0],
      ..clock_tables()
    };
    assert_eq!(fastest_cluster_clock_mhz(&other_length, &tables), None);
  }

  #[test]
  fn a_cpu_without_cluster_channels_has_no_clock() {
    assert_eq!(fastest_cluster_clock_mhz(&[], &clock_tables()), None);
  }

  /// Needs an Apple Silicon Mac: a virtual machine has no cluster channels.
  /// Prints what the clock is made of, to compare with `powermetrics`.
  #[test]
  #[ignore = "reads the real CPU clock"]
  fn live_cpu_clock() {
    let tables = CpuClockTables::read();
    println!("efficiency: {:?}", tables.efficiency);
    println!("performance: {:?}", tables.performance);
    let mut sampler = GpuUsageIOReport::new().unwrap();
    sampler.sample().unwrap();
    let mut readings = Vec::new();
    for _ in 0..20 {
      std::thread::sleep(std::time::Duration::from_secs(1));
      let clock = sampler.sample().unwrap().cpu_fastest_core_clock_mhz;
      println!("{clock:?} MHz");
      readings.extend(clock);
    }
    assert!(!readings.is_empty());
  }
}
