use std::time::Instant;

use windows::Win32::{
  Foundation::ERROR_INSUFFICIENT_BUFFER,
  System::{
    SystemInformation::{
      GROUP_AFFINITY, GROUP_RELATIONSHIP, GetLogicalProcessorInformationEx,
      PROCESSOR_GROUP_INFO, PROCESSOR_RELATIONSHIP, RelationAll, RelationGroup,
      RelationProcessorCore, RelationProcessorPackage,
      SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
    },
    Threading::{
      GetCurrentProcessorNumberEx, GetCurrentThread, GetThreadGroupAffinity,
      SetThreadGroupAffinity,
    },
  },
};
use windows::core::HRESULT;

use super::{
  super::client::{PawnIoClient, PawnIoModule},
  identity::{CpuidLeaf, cpuid_leaf, effective_family_model, vendor_id_from_leaf0},
  temperature_decode::{
    decode_intel_package_temperature, decode_intel_temperature_target,
  },
};
use crate::models::CpuCoreTemperature;

const MSR_TEMPERATURE_TARGET: u64 = 0x1a2;
const IA32_THERM_STATUS: u64 = 0x19c;
const ARROW_LAKE_SIGNATURE: u32 = 0x000c_0662;
const HYBRID_CORE_TYPE_LEAF: u32 = 0x1a;
const SILVERMONT_ATOM_C2000: u32 = 0x4d;
const SKYLAKE_U_Y_SIGNATURE: u32 = 0x0004_06e3;
const SKYLAKE_Z170_P_D3_SIGNATURE: u32 = 0x0005_06e3;
const KABY_LAKE_Z270F_SIGNATURE: u32 = 0x0009_06e9;
const COFFEE_LAKE_R0_SIGNATURE: u32 = 0x0009_06ed;
const HASWELL_E_SIGNATURE: u32 = 0x0003_06f2;
const COMET_LAKE_Q0_SIGNATURE: u32 = 0x000a_0655;
const ICE_LAKE_D1_SIGNATURE: u32 = 0x0007_06e5;
const TIGER_LAKE_B1_SIGNATURE: u32 = 0x0008_06c1;
const TIGER_LAKE_H_R0_SIGNATURE: u32 = 0x0008_06d1;
const SAPPHIRE_RAPIDS_SIGNATURE: u32 = 0x0008_06f8;
const ROCKET_LAKE_SIGNATURE: u32 = 0x000a_0671;
const RAPTOR_LAKE_J0_SIGNATURE: u32 = 0x000b_06a2;
const RAPTOR_LAKE_U_Q0_SIGNATURE: u32 = 0x000b_06a3;
const LUNAR_LAKE_B0_SIGNATURE: u32 = 0x000b_06d1;
const GRACEMONT_N0_SIGNATURE: u32 = 0x000b_06e0;
const ALDER_LAKE_S_HX: u32 = 0x0009_0672;
// The non-hybrid 6+0 die. The same signature with the hybrid flag set is excluded.
const ALDER_LAKE_S_H0_SIGNATURE: u32 = 0x0009_0675;
const ALDER_LAKE_H_P_PS: u32 = 0x0009_06a3;
const RAPTOR_LAKE_S_HX: u32 = 0x000b_0671;
const METEOR_LAKE_C0: u32 = 0x000a_06a4;
const HYBRID_CAPABILITY: u32 = 1 << 15;
const THERMAL_STATUS_CAPABILITY: u32 = 1 << 22;
const MAX_TOPOLOGY_BYTES: usize = 64 * 1024;
const HEADER_SIZE: usize =
  std::mem::offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CoreDtsProfile {
  Legacy {
    signature: u32,
    zero_offset_mask: u64,
  },
  HybridSignature(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CoreDtsBoard {
  SkylakeZ170PD3,
  KabyLakeZ270F,
}

impl CoreDtsBoard {
  pub(crate) fn product(self) -> &'static str {
    match self {
      Self::SkylakeZ170PD3 => "Z170-P D3",
      Self::KabyLakeZ270F => "STRIX Z270F GAMING",
    }
  }
}

impl CoreDtsProfile {
  pub(crate) fn supports_topology(self, topology: &CoreTopology) -> bool {
    !topology.is_two_group()
      || matches!(
        self,
        Self::Legacy {
          signature: SAPPHIRE_RAPIDS_SIGNATURE,
          ..
        }
      )
  }

  pub(crate) fn required_board(self) -> Option<CoreDtsBoard> {
    match self {
      Self::Legacy {
        signature: SKYLAKE_Z170_P_D3_SIGNATURE,
        ..
      } => Some(CoreDtsBoard::SkylakeZ170PD3),
      Self::Legacy {
        signature: KABY_LAKE_Z270F_SIGNATURE,
        ..
      } => Some(CoreDtsBoard::KabyLakeZ270F),
      _ => None,
    }
  }
}

pub(crate) fn supported_profile() -> Option<CoreDtsProfile> {
  if !cfg!(target_arch = "x86_64") {
    return None;
  }

  profile_from_cpuid(cpuid_leaf)
}

fn profile_from_cpuid(
  mut read_leaf: impl FnMut(u32) -> Option<CpuidLeaf>,
) -> Option<CoreDtsProfile> {
  let leaf0 = read_leaf(0)?;
  if leaf0.eax < 6 {
    return None;
  }
  let vendor = vendor_id_from_leaf0(leaf0);
  let leaf1 = read_leaf(1)?;
  let signature = leaf1.eax;
  if signature == ARROW_LAKE_SIGNATURE && leaf0.eax < HYBRID_CORE_TYPE_LEAF {
    return None;
  }
  let thermal_features = read_leaf(6)?.eax;
  // cpuid_leaf selects subleaf 0.
  let extended_features = read_leaf(7);
  if matches!(
    signature,
    KABY_LAKE_Z270F_SIGNATURE
      | GRACEMONT_N0_SIGNATURE
      | SAPPHIRE_RAPIDS_SIGNATURE
      | ALDER_LAKE_S_H0_SIGNATURE
  ) && (leaf0.eax < 7 || extended_features.is_none())
  {
    return None;
  }
  if matches!(
    signature,
    GRACEMONT_N0_SIGNATURE | ALDER_LAKE_S_H0_SIGNATURE
  ) && leaf1.edx & THERMAL_STATUS_CAPABILITY == 0
  {
    return None;
  }
  select_profile(
    &vendor,
    signature,
    thermal_features,
    extended_features.map_or(0, |leaf| leaf.edx),
  )
}

fn select_profile(
  vendor: &str,
  signature: u32,
  thermal_features: u32,
  extended_features: u32,
) -> Option<CoreDtsProfile> {
  if vendor != "GenuineIntel" || thermal_features & 1 == 0 {
    return None;
  }

  if signature == ARROW_LAKE_SIGNATURE && extended_features & HYBRID_CAPABILITY != 0 {
    return Some(CoreDtsProfile::HybridSignature(signature));
  }

  if extended_features & HYBRID_CAPABILITY != 0 {
    return matches!(
      signature,
      ALDER_LAKE_S_HX
        | ALDER_LAKE_H_P_PS
        | RAPTOR_LAKE_S_HX
        | METEOR_LAKE_C0
        | RAPTOR_LAKE_J0_SIGNATURE
        | RAPTOR_LAKE_U_Q0_SIGNATURE
        | LUNAR_LAKE_B0_SIGNATURE
    )
    .then_some(CoreDtsProfile::HybridSignature(signature));
  }

  Some(CoreDtsProfile::Legacy {
    signature,
    zero_offset_mask: legacy_zero_offset_mask(signature)?,
  })
}

// Full signatures have their own target offset policy. The board-gated rows
// also require local baseboard qualification in the Windows Sensor Service.
const EXACT_LEGACY_OFFSETS: &[(u32, u64)] = &[
  (HASWELL_E_SIGNATURE, 0x0f00_0000),
  (SKYLAKE_U_Y_SIGNATURE, 0),
  (SKYLAKE_Z170_P_D3_SIGNATURE, 0),
  (KABY_LAKE_Z270F_SIGNATURE, 0),
  (COFFEE_LAKE_R0_SIGNATURE, 0),
  (COMET_LAKE_Q0_SIGNATURE, 0),
  (ICE_LAKE_D1_SIGNATURE, 0),
  (TIGER_LAKE_B1_SIGNATURE, 0),
  (TIGER_LAKE_H_R0_SIGNATURE, 0),
  (SAPPHIRE_RAPIDS_SIGNATURE, 0),
  (ROCKET_LAKE_SIGNATURE, 0),
  (GRACEMONT_N0_SIGNATURE, 0),
  (ALDER_LAKE_S_H0_SIGNATURE, 0),
];

fn legacy_zero_offset_mask(signature: u32) -> Option<u64> {
  if let Some(&(_, mask)) = EXACT_LEGACY_OFFSETS
    .iter()
    .find(|&&(candidate, _)| candidate == signature)
  {
    return Some(mask);
  }

  let (family, model) = effective_family_model(signature);
  if family != 6 {
    return None;
  }

  Some(match model {
    // The direct-decode rows do not condition the DTS reference on an offset.
    0x1a | 0x1e | 0x1f | 0x25 | 0x2a | 0x2c | 0x2d | 0x2e | 0x2f | 0x3a | 0x3c | 0x3d
    | 0x45 | 0x46 | 0x47 => 0,
    0x3e | 0x4f | 0x56 => 0x0f00_0000,
    0x37
    | 0x4a
    | 0x4c
    | SILVERMONT_ATOM_C2000
    | 0x5a
    | 0x5c
    | 0x5d
    | 0x7a
    | 0x86
    | 0x96
    | 0x9c => 0x3f00_0000,
    _ => return None,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Processor {
  group: u16,
  number: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CoreTopology {
  // The active and package masks are equal after validation. Index is group ID.
  group_masks: Vec<usize>,
  // Sorted by group and representative processor, independent of record order.
  core_masks: Vec<(u16, usize)>,
}

#[cfg(test)]
pub(crate) fn synthetic_topology(core_masks: &[usize]) -> CoreTopology {
  synthetic_grouped_topology(core_masks.iter().map(|&mask| (0, mask)).collect())
}

#[cfg(test)]
pub(crate) fn synthetic_grouped_topology(cores: Vec<(u16, usize)>) -> CoreTopology {
  let group_count = usize::from(cores.iter().map(|&(group, _)| group).max().unwrap()) + 1;
  let mut active = vec![0; group_count];
  for &(group, mask) in &cores {
    active[usize::from(group)] |= mask;
  }
  let package = active
    .iter()
    .enumerate()
    .map(|(group, &mask)| (group as u16, mask))
    .collect();
  CoreTopology::validate(active, package, cores).expect("fixture topology is valid")
}

impl CoreTopology {
  fn validate(
    group_masks: Vec<usize>,
    package_masks: Vec<(u16, usize)>,
    mut cores: Vec<(u16, usize)>,
  ) -> Option<Self> {
    if !(1..=2).contains(&group_masks.len()) || package_masks.len() != group_masks.len() {
      return None;
    }

    let mut package = vec![0; group_masks.len()];
    for (group, mask) in package_masks {
      let index = usize::from(group);
      if mask == 0 || mask != *group_masks.get(index)? || package[index] != 0 {
        return None;
      }
      package[index] = mask;
    }
    if package != group_masks {
      return None;
    }

    let mut seen = vec![0; group_masks.len()];
    for &(group, mask) in &cores {
      let index = usize::from(group);
      if mask == 0 || mask & !group_masks.get(index)? != 0 || mask & seen[index] != 0 {
        return None;
      }
      seen[index] |= mask;
    }
    if seen != group_masks {
      return None;
    }

    cores.sort_unstable_by_key(|&(group, mask)| (group, mask.trailing_zeros()));
    Some(Self {
      group_masks,
      core_masks: cores,
    })
  }

  pub(crate) fn is_two_group(&self) -> bool {
    self.group_masks.len() == 2
  }

  fn contains_processor(&self, processor: Processor) -> bool {
    self
      .group_masks
      .get(usize::from(processor.group))
      .is_some_and(|mask| {
        1usize
          .checked_shl(u32::from(processor.number))
          .is_some_and(|bit| mask & bit != 0)
      })
  }
}

pub(crate) fn read_topology() -> Option<CoreTopology> {
  let mut length = 0;
  let error =
    unsafe { GetLogicalProcessorInformationEx(RelationAll, None, &mut length) }.err()?;
  if error.code() != HRESULT::from_win32(ERROR_INSUFFICIENT_BUFFER.0)
    || !(HEADER_SIZE..=MAX_TOPOLOGY_BYTES).contains(&(length as usize))
  {
    return None;
  }

  // The API requires an aligned output buffer and returns variable-size records.
  let mut words = vec![0usize; (length as usize).div_ceil(size_of::<usize>())];
  let capacity = length;
  unsafe {
    GetLogicalProcessorInformationEx(
      RelationAll,
      Some(words.as_mut_ptr().cast()),
      &mut length,
    )
  }
  .ok()?;
  if length > capacity {
    return None;
  }

  // The words are initialized, aligned, and cover the returned byte count.
  let bytes =
    unsafe { std::slice::from_raw_parts(words.as_ptr().cast(), length as usize) };
  parse_topology(bytes)
}

fn parse_topology(mut bytes: &[u8]) -> Option<CoreTopology> {
  let mut groups = None;
  let mut package = None;
  let mut cores = Vec::new();

  while !bytes.is_empty() {
    let relationship = i32::from_ne_bytes(bytes.get(..4)?.try_into().ok()?);
    let size = u32::from_ne_bytes(bytes.get(4..8)?.try_into().ok()?) as usize;
    let data = bytes.get(HEADER_SIZE..size)?;
    bytes = bytes.get(size..)?;

    if relationship == RelationGroup.0 {
      if groups.replace(active_group_masks(data)?).is_some() {
        return None;
      }
    } else if relationship == RelationProcessorPackage.0 {
      if package.replace(processor_masks(data)?).is_some() {
        return None;
      }
    } else if relationship == RelationProcessorCore.0 {
      let masks = processor_masks(data)?;
      let [mask] = masks.as_slice() else {
        return None;
      };
      cores.push(*mask);
    }
  }

  CoreTopology::validate(groups?, package?, cores)
}

fn active_group_masks(data: &[u8]) -> Option<Vec<usize>> {
  let relation = unsafe { read_record::<GROUP_RELATIONSHIP>(data) }?;
  let count = usize::from(relation.ActiveGroupCount);
  let entries = data.get(std::mem::offset_of!(GROUP_RELATIONSHIP, GroupInfo)..)?;
  if !(1..=2).contains(&count)
    || relation.ActiveGroupCount > relation.MaximumGroupCount
    || entries.len() != count * size_of::<PROCESSOR_GROUP_INFO>()
  {
    return None;
  }

  entries
    .as_chunks::<{ size_of::<PROCESSOR_GROUP_INFO>() }>()
    .0
    .iter()
    .map(|entry| {
      let group = unsafe { read_record::<PROCESSOR_GROUP_INFO>(entry) }?;
      let active = group.ActiveProcessorMask;
      (active != 0
        && u32::from(group.ActiveProcessorCount) == active.count_ones()
        && group.ActiveProcessorCount <= group.MaximumProcessorCount
        && u32::from(group.MaximumProcessorCount) <= usize::BITS)
        .then_some(active)
    })
    .collect()
}

fn processor_masks(data: &[u8]) -> Option<Vec<(u16, usize)>> {
  let relation = unsafe { read_record::<PROCESSOR_RELATIONSHIP>(data) }?;
  let count = usize::from(relation.GroupCount);
  let entries = data.get(std::mem::offset_of!(PROCESSOR_RELATIONSHIP, GroupMask)..)?;
  if !(1..=2).contains(&count) || entries.len() != count * size_of::<GROUP_AFFINITY>() {
    return None;
  }

  entries
    .as_chunks::<{ size_of::<GROUP_AFFINITY>() }>()
    .0
    .iter()
    .map(|entry| {
      let affinity = unsafe { read_record::<GROUP_AFFINITY>(entry) }?;
      Some((affinity.Group, affinity.Mask))
    })
    .collect()
}

/// The caller may use only integer-only FFI records valid for every bit pattern.
unsafe fn read_record<T: Copy>(bytes: &[u8]) -> Option<T> {
  if bytes.len() < size_of::<T>() {
    return None;
  }
  Some(unsafe { bytes.as_ptr().cast::<T>().read_unaligned() })
}

/// Persistent IntelMSR executor owned by the dedicated core-temperature worker
/// thread so steady-state 1 Hz polls reuse one open `PawnIoClient` instead of
/// reloading and hashing `IntelMSR.bin` on every tick.
#[derive(Default)]
pub(crate) struct CoreTemperatureClient {
  client: Option<PawnIoClient>,
}

impl CoreTemperatureClient {
  pub(crate) fn clear(&mut self) {
    self.client = None;
  }

  pub(crate) fn acquire(
    &mut self,
    profile: CoreDtsProfile,
    topology: &CoreTopology,
    deadline: Instant,
  ) -> Option<Vec<CpuCoreTemperature>> {
    if Instant::now() >= deadline || !profile.supports_topology(topology) {
      return None;
    }
    if self.client.is_none() {
      // Give this dedicated thread its own client so an in-flight call holds no
      // package sampler lock, while reusing it across steady-state polls.
      let (client, _) = PawnIoClient::open(PawnIoModule::IntelMsr).ok()?;
      self.client = Some(client);
    }
    let result = collect(profile, topology, deadline, self.client.as_ref()?);
    if result.is_none() {
      self.client = None;
    }
    result
  }
}

trait CoreAccess {
  type PreviousAffinity;

  fn pin(&self, processor: Processor) -> Option<Self::PreviousAffinity>;
  fn establish_singleton(&self, processor: Processor) -> bool;
  fn current_processor(&self) -> Processor;
  fn profile(&self) -> Option<CoreDtsProfile>;
  fn hybrid_core_type(&self) -> Option<u8>;
  fn read_msr(&self, msr: u64) -> Option<u64>;
  fn restore(&self, previous: Self::PreviousAffinity) -> bool;
}

fn singleton_affinity(processor: Processor) -> GROUP_AFFINITY {
  GROUP_AFFINITY {
    Mask: 1usize << processor.number,
    Group: processor.group,
    Reserved: [0; 3],
  }
}

impl CoreAccess for PawnIoClient {
  type PreviousAffinity = GROUP_AFFINITY;

  fn pin(&self, processor: Processor) -> Option<Self::PreviousAffinity> {
    let mut previous = GROUP_AFFINITY::default();
    let affinity = singleton_affinity(processor);
    unsafe { SetThreadGroupAffinity(GetCurrentThread(), &affinity, Some(&mut previous)) }
      .as_bool()
      .then_some(previous)
  }

  fn establish_singleton(&self, processor: Processor) -> bool {
    let thread = unsafe { GetCurrentThread() };
    let expected = singleton_affinity(processor);
    let mut actual = GROUP_AFFINITY::default();
    unsafe { SetThreadGroupAffinity(thread, &expected, None) }.as_bool()
      && unsafe { GetThreadGroupAffinity(thread, &mut actual) }.as_bool()
      && actual.Group == expected.Group
      && actual.Mask == expected.Mask
      && self.current_processor() == processor
  }

  fn current_processor(&self) -> Processor {
    let current = unsafe { GetCurrentProcessorNumberEx() };
    Processor {
      group: current.Group,
      number: current.Number,
    }
  }

  fn profile(&self) -> Option<CoreDtsProfile> {
    supported_profile()
  }

  fn hybrid_core_type(&self) -> Option<u8> {
    Some((cpuid_leaf(HYBRID_CORE_TYPE_LEAF)?.eax >> 24) as u8)
  }

  fn read_msr(&self, msr: u64) -> Option<u64> {
    PawnIoClient::read_msr(self, msr).ok()
  }

  fn restore(&self, previous: Self::PreviousAffinity) -> bool {
    unsafe { SetThreadGroupAffinity(GetCurrentThread(), &previous, None) }.as_bool()
  }
}

fn collect(
  profile: CoreDtsProfile,
  topology: &CoreTopology,
  deadline: Instant,
  access: &impl CoreAccess,
) -> Option<Vec<CpuCoreTemperature>> {
  if !profile.supports_topology(topology) || Instant::now() >= deadline {
    return None;
  }
  let baseline = if topology.is_two_group() {
    // The initial implicit multi-group state has no restorable group mask.
    // Establish a known singleton baseline on this disposable thread.
    let processor = access.current_processor();
    if !topology.contains_processor(processor) || !access.establish_singleton(processor) {
      return None;
    }
    Some(processor)
  } else {
    None
  };

  let mut readings = Vec::with_capacity(topology.core_masks.len());
  for &(group, mask) in &topology.core_masks {
    if Instant::now() >= deadline {
      return None;
    }
    let processor = Processor {
      group,
      number: mask.trailing_zeros() as u8,
    };
    let temperature_celsius = if let Some(previous) = access.pin(processor) {
      let reading = sample_core(profile, processor, deadline, access, baseline.is_some());
      let restored = match baseline {
        Some(processor) => access.establish_singleton(processor),
        None => access.restore(previous),
      };
      if !restored {
        return None;
      }
      reading
    } else {
      None
    };
    readings.push(CpuCoreTemperature {
      processor_group: processor.group,
      logical_processor: processor.number,
      temperature_celsius,
    });
  }
  (Instant::now() < deadline).then_some(readings)
}

fn sample_core(
  profile: CoreDtsProfile,
  processor: Processor,
  deadline: Instant,
  access: &impl CoreAccess,
  two_group: bool,
) -> Option<f32> {
  if access.current_processor() != processor
    || access.profile() != Some(profile)
    || !core_type_is_supported(profile, access)
    || Instant::now() >= deadline
    || (two_group && access.current_processor() != processor)
  {
    return None;
  }

  let target = access.read_msr(MSR_TEMPERATURE_TARGET)?;
  if Instant::now() >= deadline || (two_group && access.current_processor() != processor)
  {
    return None;
  }
  let status = access.read_msr(IA32_THERM_STATUS)?;
  if access.current_processor() != processor {
    return None;
  }

  decode_core_temperature(profile, target, status)
}

fn core_type_is_supported(profile: CoreDtsProfile, access: &impl CoreAccess) -> bool {
  match profile {
    CoreDtsProfile::Legacy { .. } => true,
    // The LP E cores share a module. Independent readings are not established.
    CoreDtsProfile::HybridSignature(LUNAR_LAKE_B0_SIGNATURE) => {
      access.hybrid_core_type() == Some(0x40)
    }
    CoreDtsProfile::HybridSignature(_) => {
      matches!(access.hybrid_core_type(), Some(0x40 | 0x20))
    }
  }
}

fn decode_core_temperature(
  profile: CoreDtsProfile,
  target: u64,
  status: u64,
) -> Option<f32> {
  if status & (1 << 31) == 0
    || matches!(profile, CoreDtsProfile::Legacy { zero_offset_mask, .. } if target & zero_offset_mask != 0)
  {
    return None;
  }

  // These exact profiles have conflicting evidence about status bit 23.
  // Reject an ambiguous sample before applying the documented seven-bit decode.
  if status & (1 << 23) != 0
    && matches!(
      profile,
      CoreDtsProfile::Legacy {
        signature: TIGER_LAKE_B1_SIGNATURE
          | TIGER_LAKE_H_R0_SIGNATURE
          | ALDER_LAKE_S_H0_SIGNATURE,
        ..
      } | CoreDtsProfile::HybridSignature(
        ALDER_LAKE_S_HX
          | ALDER_LAKE_H_P_PS
          | RAPTOR_LAKE_S_HX
          | METEOR_LAKE_C0
          | RAPTOR_LAKE_J0_SIGNATURE
          | RAPTOR_LAKE_U_Q0_SIGNATURE
      )
    )
  {
    return None;
  }

  // The admitted target byte is the DTS reference. Do not subtract the
  // TCC activation offset from it.
  let target = decode_intel_temperature_target(target).ok()?;
  decode_intel_package_temperature(target, status).ok()
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::cell::{Cell, RefCell};
  use std::time::Duration;

  const BLOOMFIELD_SIGNATURE: u32 = 0x0001_06a4;
  const HYBRID_SIGNATURES: [u32; 6] = [
    ALDER_LAKE_S_HX,
    ALDER_LAKE_H_P_PS,
    RAPTOR_LAKE_S_HX,
    METEOR_LAKE_C0,
    RAPTOR_LAKE_J0_SIGNATURE,
    RAPTOR_LAKE_U_Q0_SIGNATURE,
  ];
  const LEGACY_PROFILE: CoreDtsProfile = CoreDtsProfile::Legacy {
    signature: BLOOMFIELD_SIGNATURE,
    zero_offset_mask: 0,
  };
  const SILVERMONT_PROFILE: CoreDtsProfile = CoreDtsProfile::Legacy {
    signature: 0x0004_06d8,
    zero_offset_mask: 0x3f00_0000,
  };

  #[test]
  fn core_model_gate_is_independent_of_package_capability() {
    // Synthetic leaf-6 values reflect the two DTS-only observations in the spec.
    for (signature, zero_offset_mask, leaf6) in [
      (BLOOMFIELD_SIGNATURE, 0, 0x03),
      (0x0004_06d8, 0x3f00_0000, 0x05),
      (0x0002_06a7, 0, 0x41),
    ] {
      assert_eq!(
        select_profile("GenuineIntel", signature, leaf6, 0),
        Some(CoreDtsProfile::Legacy {
          signature,
          zero_offset_mask
        })
      );
    }
    for leaf6 in [0, 0x40] {
      assert_eq!(
        select_profile("GenuineIntel", BLOOMFIELD_SIGNATURE, leaf6, 0),
        None
      );
    }
    assert_eq!(select_profile("GenuineIntel", 0x0004_06e8, 0x41, 0), None);
    assert_eq!(select_profile("GenuineIntel", 0x0000_05d8, 0x41, 0), None);
    assert_eq!(
      select_profile("AuthenticAMD", BLOOMFIELD_SIGNATURE, 0x41, 0),
      None
    );
  }

  // Synthetic CPUID signatures for each additional display model. These
  // fixtures intentionally do not identify observed processor products.
  const ADDED_LEGACY_CASES: [(u32, u64); 22] = [
    (0x0002_0651, 0),
    (0x0002_06c1, 0),
    (0x0002_06f1, 0),
    (0x0003_06a1, 0),
    (0x0003_06c1, 0),
    (0x0004_0651, 0),
    (0x0004_0661, 0),
    (0x0003_06d1, 0),
    (0x0004_0671, 0),
    (0x0003_06e1, 0x0f00_0000),
    (0x0004_06f1, 0x0f00_0000),
    (0x0005_0661, 0x0f00_0000),
    (0x0003_0671, 0x3f00_0000),
    (0x0004_06a1, 0x3f00_0000),
    (0x0004_06c1, 0x3f00_0000),
    (0x0005_06a1, 0x3f00_0000),
    (0x0005_06d1, 0x3f00_0000),
    (0x0005_06c1, 0x3f00_0000),
    (0x0007_06a1, 0x3f00_0000),
    (0x0008_0661, 0x3f00_0000),
    (0x0009_0661, 0x3f00_0000),
    (0x0009_06c1, 0x3f00_0000),
  ];

  fn synthetic_legacy_profile(
    signature: u32,
    thermal_features: u32,
    leaf7_edx: Option<u32>,
  ) -> Option<CoreDtsProfile> {
    synthetic_profile(signature, 0, thermal_features, leaf7_edx, None)
  }

  fn synthetic_profile(
    signature: u32,
    leaf1_edx: u32,
    thermal_features: u32,
    leaf7_edx: Option<u32>,
    leaf1a_eax: Option<u32>,
  ) -> Option<CoreDtsProfile> {
    let mut requested = Vec::new();
    let profile = profile_from_cpuid(|leaf| {
      requested.push(leaf);
      let (eax, ebx, ecx, edx) = match leaf {
        0 => (
          match (leaf1a_eax, leaf7_edx) {
            (Some(_), _) => 0x1a,
            (None, Some(_)) if signature == 0x0003_06f2 => 0x0b,
            (None, Some(_)) => 7,
            (None, None) => 6,
          },
          u32::from_le_bytes(*b"Genu"),
          u32::from_le_bytes(*b"ntel"),
          u32::from_le_bytes(*b"ineI"),
        ),
        1 => (signature, 0, 0, leaf1_edx),
        6 => (thermal_features, 0, 0, 0),
        7 => (0, 0, 0, leaf7_edx?),
        // Synthetic Haswell-E core-level count inconsistent with the Windows masks.
        0x0b if signature == 0x0003_06f2 => (0, 1, 2 << 8, 0),
        0x1a => (leaf1a_eax?, 0, 0, 0),
        0x8000_0003..=0x8000_0004 => (0, 0, 0, 0),
        0x8000_0000 => (0x8000_0004, 0, 0, 0),
        0x8000_0002 => (
          u32::from_le_bytes(*b"Synt"),
          u32::from_le_bytes(*b"heti"),
          u32::from_le_bytes(*b"c Le"),
          u32::from_le_bytes(*b"gacy"),
        ),
        _ => return None,
      };
      Some(CpuidLeaf { eax, ebx, ecx, edx })
    });
    assert_eq!(requested, [0, 1, 6, 7]);
    profile
  }

  #[test]
  fn every_added_legacy_model_uses_its_offset_gate_without_a_brand_or_package_gate() {
    let status = (1 << 31) | (30 << 16);
    let target = 100 << 16;
    for (signature, zero_offset_mask) in ADDED_LEGACY_CASES {
      let expected = CoreDtsProfile::Legacy {
        signature,
        zero_offset_mask,
      };
      for thermal_features in [1, 0x41] {
        let profile =
          synthetic_legacy_profile(signature, thermal_features, Some(0)).unwrap();
        assert_eq!(profile, expected, "signature {signature:#x}");
        assert_eq!(decode_core_temperature(profile, target, status), Some(70.0));
        assert_eq!(
          decode_core_temperature(profile, target, status & !(1 << 31)),
          None
        );
        assert_eq!(decode_core_temperature(profile, 0, status), None);
        for offset_bit in [1 << 24, 1 << 28] {
          assert_eq!(
            decode_core_temperature(profile, target | offset_bit, status),
            (offset_bit & zero_offset_mask == 0).then_some(70.0),
            "signature {signature:#x}, offset bit {offset_bit:#x}",
          );
        }
      }
      assert_eq!(synthetic_legacy_profile(signature, 0, Some(0)), None);
      assert_eq!(synthetic_legacy_profile(signature, 0x40, Some(0)), None);
    }
  }

  #[test]
  fn undocumented_legacy_models_remain_ineligible_even_with_dts() {
    for signature in [
      0x0000_06f1,
      0x0001_06c1,
      0x0003_06f1,
      0x0004_06e1,
      0x0005_06e1,
    ] {
      assert_eq!(synthetic_legacy_profile(signature, 0x41, Some(0)), None);
    }
  }

  const SKYLAKE_FIXTURE: CoreDtsProfile = CoreDtsProfile::Legacy {
    signature: 0x0004_06e3,
    zero_offset_mask: 0,
  };

  #[test]
  fn skylake_u_y_requires_exact_signature_dts_and_no_hybrid_flag() {
    for ptm in [0, 1 << 6] {
      for leaf7_edx in [None, Some(0)] {
        assert_eq!(
          synthetic_legacy_profile(0x0004_06e3, 1 | ptm, leaf7_edx),
          Some(SKYLAKE_FIXTURE)
        );
      }
      assert_eq!(synthetic_legacy_profile(0x0004_06e3, ptm, Some(0)), None);
      assert_eq!(
        synthetic_legacy_profile(0x0004_06e3, 1 | ptm, Some(HYBRID_CAPABILITY)),
        None
      );
    }
    for excluded in [0x0004_06e2, 0x0004_06e4, 0x0005_06e2] {
      assert_eq!(synthetic_legacy_profile(excluded, 0x41, Some(0)), None);
    }
  }

  const NEW_LEGACY_SIGNATURES: [u32; 10] = [
    0x0003_06f2,
    0x0005_06e3,
    0x0009_06e9,
    0x0009_06ed,
    0x000a_0655,
    0x0007_06e5,
    0x0008_06c1,
    0x0008_06d1,
    0x0008_06f8,
    0x000a_0671,
  ];

  #[test]
  fn additional_legacy_signatures_require_dts_and_reject_adjacent_signatures() {
    for signature in NEW_LEGACY_SIGNATURES {
      for ptm in [0, 1 << 6] {
        let profile = synthetic_legacy_profile(signature, ptm | 1, Some(0)).unwrap();
        assert!(matches!(profile, CoreDtsProfile::Legacy { .. }));
        assert_eq!(synthetic_legacy_profile(signature, ptm, Some(0)), None);
        assert_eq!(
          synthetic_legacy_profile(signature, ptm | 1, Some(HYBRID_CAPABILITY)),
          None
        );
      }
    }
    for excluded in [
      0x0003_06f1,
      0x0003_06f4,
      0x0005_06e2,
      0x0005_06e4,
      0x0009_06e8,
      0x0009_06ea,
      0x0009_06eb,
      0x0009_06ec,
      0x000a_0652,
      0x000a_0653,
      0x000a_0654,
      0x000a_0660,
      0x0007_06e4,
      0x0007_06e6,
      0x0006_06a6,
      0x0008_06c0,
      0x0008_06c2,
      0x0008_06d0,
      0x0008_06d2,
      0x0008_06f5,
      0x0008_06f6,
      0x0008_06f7,
      0x000c_06f2,
      0x000a_0670,
      0x000a_0672,
    ] {
      assert_eq!(synthetic_legacy_profile(excluded, 1, Some(0)), None);
    }
    assert_eq!(synthetic_legacy_profile(0x0009_06e9, 1, None), None);
    assert_eq!(synthetic_legacy_profile(0x0008_06f8, 1, None), None);
  }

  #[test]
  fn additional_legacy_decode_respects_calibrated_targets_and_exact_offset_scope() {
    for (signature, target, status, expected) in [
      // Synthetic pairs for the two Haswell-E/Xeon E5 v3 decode outcomes.
      (0x0003_06f2, 0x0064_0000, 0x8845_0000, 31.0),
      (0x0003_06f2, 0x0064_0000, 0x8849_0000, 27.0),
      (0x0005_06e3, 0x0064_1400, 0x8849_0008, 27.0),
      (0x0009_06e9, 0x0064_140d, 0x8842_0800, 34.0),
      (0x0009_06e9, 0x0064_140d, 0x8841_0800, 35.0),
      (0x0009_06e9, 0x0064_140d, 0x8834_0800, 48.0),
      (0x0009_06ed, 0x0064_0e41, 0x8842_0800, 34.0),
      (0x0009_06ed, 0x0064_0e41, 0x8841_0800, 35.0),
      (0x000a_0655, 0x0064_1200, 0x883d_0000, 39.0),
      (0x0007_06e5, 0x0564_0000, 0x8830_0a82, 52.0),
      (0x0008_06c1, 0x8064_0000, 0x8822_8282, 66.0),
      (0x0008_06d1, 0x8364_0000, 0x8843_8808, 33.0),
      (0x0008_06d1, 0x8364_0000, 0x883f_8808, 37.0),
      (0x0008_06f8, 0x045e_0800, 0x8845_0800, 25.0),
      (0x0008_06f8, 0x045e_0800, 0x8846_0800, 24.0),
      (0x0008_06f8, 0x805f_0800, 0x883a_0400, 37.0),
      (0x0008_06f8, 0x805f_0800, 0x883d_0400, 34.0),
      (0x000a_0671, 0x8064_1000, 0x884d_0000, 23.0),
      (0x000a_0671, 0x8064_0a00, 0x8845_8800, 31.0),
    ] {
      let profile = synthetic_legacy_profile(signature, 1, Some(0)).unwrap();
      assert_eq!(
        decode_core_temperature(profile, target, status),
        Some(expected)
      );
      assert_eq!(decode_core_temperature(profile, 0, status), None);
      assert_eq!(decode_core_temperature(profile, u64::MAX, status), None);
      assert_eq!(decode_core_temperature(profile, target, u64::MAX), None);
      assert_eq!(
        decode_core_temperature(profile, target, status & !(1 << 31)),
        None
      );
      assert_eq!(
        decode_core_temperature(profile, target | (1 << 27), status),
        (signature != 0x0003_06f2).then_some(expected)
      );
      assert_eq!(
        decode_core_temperature(profile, target | (1 << 28) | 0x7f, status),
        Some(expected)
      );
      for (reference, delta, result) in [
        (49, 0, None),
        (50, 0, Some(50.0)),
        (100, 0, Some(100.0)),
        (120, 0, Some(120.0)),
        (121, 0, None),
        (100, 100, None),
      ] {
        assert_eq!(
          decode_core_temperature(profile, reference << 16, (1 << 31) | (delta << 16)),
          result
        );
      }
    }
  }

  #[test]
  fn coffee_lake_r0_does_not_inherit_kaby_lakes_board_gate() {
    let r0 = synthetic_legacy_profile(0x0009_06ed, 1, Some(0)).unwrap();
    assert_eq!(r0.required_board(), None);
    let kaby = synthetic_legacy_profile(0x0009_06e9, 1, Some(0)).unwrap();
    assert_eq!(kaby.required_board(), Some(CoreDtsBoard::KabyLakeZ270F));
  }

  #[test]
  fn skylake_u_y_decode_is_independent_of_bits_outside_the_target_byte() {
    for (target, status, expected) in [
      (0x0364_0000, 0x8820_0800, 68.0),
      (0x0364_0000, 0x8838_0800, 44.0),
      (0x8a64_0080, 0x8825_3800, 63.0),
    ] {
      // Start with the specification's observed words and vary the offset
      // and neighboring metadata in the synthetic words.
      let target_byte = target & 0x00ff_0000;
      for word in [target, target_byte, target_byte | 0xbf00_5500] {
        assert_eq!(
          decode_core_temperature(SKYLAKE_FIXTURE, word, status),
          Some(expected)
        );
      }
    }
    for (target, delta, expected) in [
      (0, 0, None),
      (49, 0, None),
      (50, 0, Some(50.0)),
      (120, 0, Some(120.0)),
      (121, 0, None),
      (100, 100, None),
      (100, 101, None),
    ] {
      assert_eq!(
        decode_core_temperature(SKYLAKE_FIXTURE, target << 16, (1 << 31) | (delta << 16)),
        expected
      );
    }
  }

  #[test]
  fn hybrid_gate_requires_the_exact_full_signature_and_flag() {
    for signature in HYBRID_SIGNATURES
      .into_iter()
      .chain([LUNAR_LAKE_B0_SIGNATURE])
    {
      for thermal_features in [1, 0x41] {
        assert_eq!(
          select_profile(
            "GenuineIntel",
            signature,
            thermal_features,
            HYBRID_CAPABILITY
          ),
          Some(CoreDtsProfile::HybridSignature(signature))
        );
      }
      assert_eq!(select_profile("GenuineIntel", signature, 0x41, 0), None);
      assert_eq!(
        select_profile("GenuineIntel", signature, 0x40, HYBRID_CAPABILITY),
        None
      );
      assert_eq!(
        select_profile("AuthenticAMD", signature, 0x41, HYBRID_CAPABILITY),
        None
      );
    }
    for other_signature in [
      0x0009_0675, // The separate non-hybrid Alder Lake-S H0 scope rejects hybrid.
      0x0009_06a2,
      0x0009_06a4,
      0x000a_06a3,
      0x000a_06a5,
      0x000b_06f2,
      0x000b_0672,
      0x000b_06a8,
      0x000b_06d0,
      0x000b_06d2,
      0x000b_06e0, // The separate non-hybrid Gracemont scope rejects hybrid.
      BLOOMFIELD_SIGNATURE,
    ] {
      assert_eq!(
        select_profile("GenuineIntel", other_signature, 0x41, HYBRID_CAPABILITY),
        None
      );
    }
  }

  const GRACEMONT_FIXTURE: CoreDtsProfile = CoreDtsProfile::Legacy {
    signature: 0x000b_06e0,
    zero_offset_mask: 0,
  };

  #[test]
  fn gracemont_requires_exact_nonhybrid_cpuid_with_thermal_status_and_dts() {
    let signature = 0x000b_06e0;
    let thermal_status = 1 << 22;
    for ptm in [0, 1 << 6] {
      for core_type in [None, Some(0x2000_0001)] {
        assert_eq!(
          synthetic_profile(signature, thermal_status, ptm | 1, Some(0), core_type),
          Some(GRACEMONT_FIXTURE)
        );
      }
      for (signature, leaf1, leaf6, leaf7) in [
        (0x000b_06e1, thermal_status, ptm | 1, Some(0)),
        (0x000b_06f0, thermal_status, ptm | 1, Some(0)),
        (signature, 0, ptm | 1, Some(0)),
        (signature, thermal_status, ptm, Some(0)),
        (signature, thermal_status, ptm | 1, Some(HYBRID_CAPABILITY)),
        (signature, thermal_status, ptm | 1, None),
      ] {
        assert_eq!(
          synthetic_profile(signature, leaf1, leaf6, leaf7, None),
          None
        );
      }
    }
  }

  #[test]
  fn gracemont_uses_seven_bit_delta_with_the_bounded_offset_independent_target() {
    for (target, status, expected) in [
      (0x9169_0000, 0x8841_0000, Some(40.0)),
      (0x9169_0000, 0x882c_0800, Some(61.0)),
      (0x8069_0000, 0x8835_2000, Some(52.0)),
      (0xbf69_007f, 0x8835_2000, Some(52.0)),
      (0x8069_0000, 0x88b5_2000, Some(52.0)),
      (0x8069_0000, 0x8869_0000, None),
      (0x8069_0000, 0x886e_0000, None),
      (0x8069_0000, 0x0835_2000, None),
    ] {
      assert_eq!(
        decode_core_temperature(GRACEMONT_FIXTURE, target, status),
        expected
      );
    }
    for (target, expected) in [
      (0, None),
      (49, None),
      (50, Some(50.0)),
      (120, Some(120.0)),
      (121, None),
    ] {
      assert_eq!(
        decode_core_temperature(GRACEMONT_FIXTURE, target << 16, 1 << 31),
        expected
      );
    }
  }

  #[test]
  fn hybrid_decode_uses_tjmax_at_zero_and_nonzero_tcc_offsets() {
    for signature in HYBRID_SIGNATURES {
      let profile = CoreDtsProfile::HybridSignature(signature);
      for (offset, other_bits) in [(0, 0), (10, 0), (10, 0x55aa), (63, 0xffff)] {
        for (target, digital_readout, expected) in [
          (49, 0, None),
          (50, 0, Some(50.0)),
          (50, 50, None),
          (100, 30, Some(70.0)),
          (100, 0, Some(100.0)),
          (110, 59, Some(51.0)),
          (110, 0, Some(110.0)),
          (120, 0, Some(120.0)),
          (121, 0, None),
        ] {
          let target_word = (target << 16) | (offset << 24) | other_bits;
          let status = (1 << 31) | (digital_readout << 16);
          assert_eq!(
            decode_core_temperature(profile, target_word, status),
            expected
          );
        }
      }
    }
  }

  #[test]
  fn core_decode_requires_validity_a_plausible_target_and_positive_temperature() {
    let valid = 1 << 31;
    assert_eq!(
      decode_core_temperature(LEGACY_PROFILE, 100 << 16, valid | (42 << 16)),
      Some(58.0)
    );
    assert_eq!(
      decode_core_temperature(LEGACY_PROFILE, 50 << 16, valid),
      Some(50.0)
    );
    assert_eq!(
      decode_core_temperature(LEGACY_PROFILE, 120 << 16, valid),
      Some(120.0)
    );
    assert_eq!(
      decode_core_temperature(LEGACY_PROFILE, 50 << 16, valid | (49 << 16)),
      Some(1.0)
    );

    for target in [0, 49, 121] {
      assert_eq!(
        decode_core_temperature(LEGACY_PROFILE, target << 16, valid),
        None
      );
    }
    assert_eq!(
      decode_core_temperature(LEGACY_PROFILE, 50 << 16, 49 << 16),
      None
    );
    assert_eq!(
      decode_core_temperature(LEGACY_PROFILE, 50 << 16, valid | (50 << 16)),
      None
    );
    assert_eq!(
      decode_core_temperature(LEGACY_PROFILE, 50 << 16, valid | (127 << 16)),
      None
    );
    assert_eq!(
      decode_core_temperature(SILVERMONT_PROFILE, 100 << 16, valid),
      Some(100.0)
    );
    for offset in [1, 0x20, 0x3f] {
      assert_eq!(
        decode_core_temperature(SILVERMONT_PROFILE, (100 << 16) | (offset << 24), valid),
        None
      );
    }
  }

  // Synthetic bytes are laid out with the Windows bindings' ABI offsets.
  fn processor_record(relationship: i32, group: u16, mask: usize) -> Vec<u8> {
    let mut data = vec![0; size_of::<PROCESSOR_RELATIONSHIP>()];
    let count = std::mem::offset_of!(PROCESSOR_RELATIONSHIP, GroupCount);
    data[count..count + 2].copy_from_slice(&1u16.to_ne_bytes());
    let affinity = std::mem::offset_of!(PROCESSOR_RELATIONSHIP, GroupMask);
    let mask_offset = affinity + std::mem::offset_of!(GROUP_AFFINITY, Mask);
    data[mask_offset..mask_offset + size_of::<usize>()]
      .copy_from_slice(&mask.to_ne_bytes());
    let group_offset = affinity + std::mem::offset_of!(GROUP_AFFINITY, Group);
    data[group_offset..group_offset + 2].copy_from_slice(&group.to_ne_bytes());
    record(relationship, &data)
  }

  fn group_record(group_count: u16, mask: usize) -> Vec<u8> {
    let mut data = vec![0; size_of::<GROUP_RELATIONSHIP>()];
    let maximum = std::mem::offset_of!(GROUP_RELATIONSHIP, MaximumGroupCount);
    let active = std::mem::offset_of!(GROUP_RELATIONSHIP, ActiveGroupCount);
    data[maximum..maximum + 2].copy_from_slice(&group_count.to_ne_bytes());
    data[active..active + 2].copy_from_slice(&group_count.to_ne_bytes());
    let group_info = std::mem::offset_of!(GROUP_RELATIONSHIP, GroupInfo);
    data
      [group_info + std::mem::offset_of!(PROCESSOR_GROUP_INFO, MaximumProcessorCount)] =
      usize::BITS as u8;
    data[group_info + std::mem::offset_of!(PROCESSOR_GROUP_INFO, ActiveProcessorCount)] =
      mask.count_ones() as u8;
    let active_mask =
      group_info + std::mem::offset_of!(PROCESSOR_GROUP_INFO, ActiveProcessorMask);
    data[active_mask..active_mask + size_of::<usize>()]
      .copy_from_slice(&mask.to_ne_bytes());
    record(RelationGroup.0, &data)
  }

  fn record(relationship: i32, data: &[u8]) -> Vec<u8> {
    let length = HEADER_SIZE + data.len();
    let mut bytes = vec![0; HEADER_SIZE];
    bytes[..4].copy_from_slice(&relationship.to_ne_bytes());
    bytes[4..8].copy_from_slice(&(length as u32).to_ne_bytes());
    bytes.extend_from_slice(data);
    bytes
  }

  #[cfg(target_pointer_width = "64")]
  #[test]
  fn sapphire_rapids_parses_two_groups_with_72_active_logical_processors() {
    assert!(synthetic_legacy_profile(0x0008_06f8, 1, Some(0)).is_some());

    // RelationGroup supplies a variable-length GroupInfo array. Model 64
    // active logical processors in the first group and eight in the second.
    let first = group_record(2, usize::MAX);
    let second = group_record(1, 0xff);
    let group_info = HEADER_SIZE + std::mem::offset_of!(GROUP_RELATIONSHIP, GroupInfo);
    let group = record(
      RelationGroup.0,
      &[&first[HEADER_SIZE..], &second[group_info..]].concat(),
    );
    let package = processor_record(RelationProcessorPackage.0, 0, usize::MAX);
    let second_mask = processor_record(RelationProcessorPackage.0, 1, 0xff);
    let group_count = std::mem::offset_of!(PROCESSOR_RELATIONSHIP, GroupCount);
    let group_mask =
      HEADER_SIZE + std::mem::offset_of!(PROCESSOR_RELATIONSHIP, GroupMask);
    let mut package = [&package[HEADER_SIZE..], &second_mask[group_mask..]].concat();
    package[group_count..group_count + size_of::<u16>()]
      .copy_from_slice(&2u16.to_ne_bytes());

    let mut core_records = Vec::new();
    for (group, physical_cores) in [(0, 32), (1, 4)] {
      for core in 0..physical_cores {
        core_records.push(processor_record(
          RelationProcessorCore.0,
          group,
          0b11 << (2 * core),
        ));
      }
    }
    let package = record(RelationProcessorPackage.0, &package);
    let normal = [&group[..], &package[..], &core_records.concat()[..]].concat();
    let reversed_cores = core_records
      .iter()
      .rev()
      .flatten()
      .copied()
      .collect::<Vec<_>>();
    let reordered = [&reversed_cores[..], &package[..], &group[..]].concat();
    let topology = parse_topology(&normal).unwrap();
    assert_eq!(parse_topology(&reordered), Some(topology.clone()));

    // Retain the declared two-element counts when truncating the records.
    let short_group = record(RelationGroup.0, &first[HEADER_SIZE..]);
    let short_package = record(
      RelationProcessorPackage.0,
      &package[HEADER_SIZE..package.len() - size_of::<GROUP_AFFINITY>()],
    );
    for bytes in [
      [&short_group[..], &package[..], &core_records.concat()[..]].concat(),
      [&group[..], &short_package[..], &core_records.concat()[..]].concat(),
      [
        &group[..],
        &package[..],
        &package[..],
        &core_records.concat()[..],
      ]
      .concat(),
    ] {
      assert_eq!(parse_topology(&bytes), None);
    }
    assert_eq!(topology.group_masks, [usize::MAX, 0xff]);
    assert_eq!(topology.core_masks.len(), 36);
    let sapphire = synthetic_legacy_profile(0x0008_06f8, 1, Some(0)).unwrap();
    assert!(sapphire.supports_topology(&topology));
    assert!(!LEGACY_PROFILE.supports_topology(&topology));

    let mut fixture = Fixture::grouped();
    let deadline = Instant::now() + Duration::from_secs(1);
    assert_eq!(collect(LEGACY_PROFILE, &topology, deadline, &fixture), None);
    assert!(fixture.calls.borrow().is_empty());
    fixture.fault_group_one = true;
    let readings = collect(sapphire, &topology, deadline, &fixture).unwrap();
    assert_eq!(readings.len(), 36);
    assert_eq!(readings[0].processor_group, 0);
    assert_eq!(readings[0].logical_processor, 0);
    assert_eq!(readings[0].temperature_celsius, Some(58.0));
    assert_eq!(readings[32].processor_group, 1);
    assert_eq!(readings[32].logical_processor, 0);
    assert_eq!(readings[32].temperature_celsius, None);
    let expected = (0..32)
      .map(|core| (0, core * 2))
      .chain((0..4).map(|core| (1, core * 2)))
      .flat_map(|(group, number)| {
        [MSR_TEMPERATURE_TARGET, IA32_THERM_STATUS]
          .map(|msr| (Processor { group, number }, msr))
      })
      .collect::<Vec<_>>();
    let calls = fixture.calls.borrow();
    assert_eq!(
      calls
        .iter()
        .filter_map(|call| match call {
          Call::ReadGroup(processor, msr) => Some((*processor, *msr)),
          _ => None,
        })
        .collect::<Vec<_>>(),
      expected
    );
  }

  #[test]
  fn two_group_windows_masks_must_be_complete_disjoint_and_order_independent() {
    let expected = synthetic_grouped_topology(vec![(0, 0b11), (1, 0b01), (1, 0b10)]);
    let groups = vec![0b11, 0b11];
    let package = vec![(0, 0b11), (1, 0b11)];
    let cores = vec![(0, 0b11), (1, 0b01), (1, 0b10)];
    assert_eq!(
      CoreTopology::validate(
        groups.clone(),
        package.iter().copied().rev().collect(),
        cores.iter().copied().rev().collect(),
      ),
      Some(expected)
    );
    for invalid_package in [
      vec![(0, 0b11), (0, 0b11)],
      vec![(0, 0b11), (2, 0b11)],
      vec![(0, 0b11), (1, 0b01)],
      vec![(0, 0b11), (1, 0)],
    ] {
      assert_eq!(
        CoreTopology::validate(groups.clone(), invalid_package, cores.clone()),
        None
      );
    }
    for invalid_cores in [
      vec![(0, 0b11), (1, 0b01), (1, 0b01)],
      vec![(0, 0b11), (1, 0b01)],
      vec![(0, 0b11), (1, 0b111)],
    ] {
      assert_eq!(
        CoreTopology::validate(groups.clone(), package.clone(), invalid_cores),
        None
      );
    }
    assert_eq!(CoreTopology::validate(vec![3, 3, 1], package, cores), None);
  }

  #[test]
  fn windows_records_require_one_complete_disjoint_package_in_one_active_group() {
    let group = group_record(1, 0b1111);
    let package = processor_record(RelationProcessorPackage.0, 0, 0b1111);
    let first = processor_record(RelationProcessorCore.0, 0, 0b0101);
    let second = processor_record(RelationProcessorCore.0, 0, 0b1010);
    let ordered = [
      group.clone(),
      package.clone(),
      first.clone(),
      second.clone(),
    ]
    .concat();
    let reordered = [
      second.clone(),
      group.clone(),
      first.clone(),
      package.clone(),
    ]
    .concat();
    let expected = synthetic_topology(&[0b0101, 0b1010]);
    assert_eq!(parse_topology(&ordered), Some(expected.clone()));
    assert_eq!(parse_topology(&reordered), Some(expected));
    assert_eq!(parse_topology(&ordered[..ordered.len() - 1]), None);

    for invalid in [
      [
        group_record(2, 0b1111),
        package.clone(),
        first.clone(),
        second.clone(),
      ]
      .concat(),
      [
        group.clone(),
        package.clone(),
        first.clone(),
        second.clone(),
        package.clone(),
      ]
      .concat(),
      [group.clone(), package.clone(), first.clone()].concat(),
      [group.clone(), package.clone(), first.clone(), first.clone()].concat(),
      [
        group.clone(),
        package.clone(),
        first.clone(),
        processor_record(RelationProcessorCore.0, 1, 0b1010),
      ]
      .concat(),
      [
        group.clone(),
        package.clone(),
        first.clone(),
        processor_record(RelationProcessorCore.0, 0, 0b11010),
      ]
      .concat(),
      [
        group,
        processor_record(RelationProcessorPackage.0, 0, 0b0111),
        first,
        second,
      ]
      .concat(),
      [0; HEADER_SIZE].to_vec(),
    ] {
      assert_eq!(parse_topology(&invalid), None);
    }
  }

  #[derive(Clone, Copy, PartialEq, Eq)]
  enum Failure {
    Pin,
    Target,
    Status,
    InvalidStatus,
    AmbiguousStatusBit,
    NoThermalStatus,
    NoDts,
    MissingLeaf7,
    DifferentSignature,
    NoHybridFlag,
    UnexpectedHybridFlag,
    WrongProcessorAfterPin,
    MissingCoreType,
    UnknownCoreType,
    MovedAfterStatus,
    Restore,
  }

  #[derive(Debug, PartialEq, Eq)]
  enum Call {
    Pin(u8),
    Read(u8, u64),
    Restore(u8),
    Singleton(Processor),
    ReadGroup(Processor, u64),
  }

  struct Fixture {
    current: Cell<Processor>,
    failure: (u8, Failure),
    calls: RefCell<Vec<Call>>,
    signature: u32,
    thermal_features: u32,
    extended_features: u32,
    target_by_core_type: [u64; 2],
    status_word: u64,
    performance_mask: usize,
    grouped: bool,
    singleton_failure: Option<usize>,
    restrict_group_one: bool,
    fault_group_one: bool,
    move_group_one_after_target: bool,
  }

  impl Fixture {
    fn new(failure: (u8, Failure)) -> Self {
      Self {
        current: Cell::new(Processor {
          group: 0,
          number: 7,
        }),
        failure,
        calls: RefCell::default(),
        signature: BLOOMFIELD_SIGNATURE,
        thermal_features: 0x41,
        extended_features: 0,
        target_by_core_type: [100 << 16; 2],
        status_word: (1 << 31) | (42 << 16),
        performance_mask: 1,
        grouped: false,
        singleton_failure: None,
        restrict_group_one: false,
        fault_group_one: false,
        move_group_one_after_target: false,
      }
    }

    fn grouped() -> Self {
      let mut fixture = Self::new((u8::MAX, Failure::Pin));
      fixture.signature = 0x0008_06f8;
      fixture.thermal_features = 1;
      fixture.grouped = true;
      fixture.current.set(Processor {
        group: 0,
        number: 0,
      });
      fixture
    }

    fn hybrid(signature: u32, failure: (u8, Failure)) -> Self {
      Self {
        signature,
        extended_features: HYBRID_CAPABILITY,
        ..Self::new(failure)
      }
    }
  }

  impl CoreAccess for Fixture {
    type PreviousAffinity = (u8, Processor);

    fn pin(&self, processor: Processor) -> Option<Self::PreviousAffinity> {
      self.calls.borrow_mut().push(Call::Pin(processor.number));
      if self.failure == (processor.number, Failure::Pin)
        || (self.restrict_group_one && processor.group == 1)
      {
        return None;
      }
      let current = if self.failure == (processor.number, Failure::WrongProcessorAfterPin)
      {
        Processor {
          group: 1,
          ..processor
        }
      } else {
        processor
      };
      Some((processor.number, self.current.replace(current)))
    }

    fn establish_singleton(&self, processor: Processor) -> bool {
      let mut calls = self.calls.borrow_mut();
      calls.push(Call::Singleton(processor));
      let singleton_count = calls
        .iter()
        .filter(|call| matches!(call, Call::Singleton(_)))
        .count();
      if self.singleton_failure == Some(singleton_count) {
        return false;
      }
      self.current.set(processor);
      true
    }

    fn current_processor(&self) -> Processor {
      self.current.get()
    }

    fn profile(&self) -> Option<CoreDtsProfile> {
      let target = self.current.get().number;
      let signature = if self.failure == (target, Failure::DifferentSignature) {
        if self.extended_features == 0 {
          self.signature ^ 1
        } else if self.signature == ALDER_LAKE_S_HX {
          RAPTOR_LAKE_S_HX
        } else {
          ALDER_LAKE_S_HX
        }
      } else {
        self.signature
      };
      let thermal_features = if self.failure == (target, Failure::NoDts) {
        self.thermal_features & !1
      } else {
        self.thermal_features
      };
      let extended_features = if self.failure == (target, Failure::NoHybridFlag) {
        0
      } else if self.failure == (target, Failure::UnexpectedHybridFlag) {
        HYBRID_CAPABILITY
      } else {
        self.extended_features
      };
      let leaf1_edx = if self.failure == (target, Failure::NoThermalStatus) {
        0
      } else {
        1 << 22
      };
      let leaf7_edx =
        (self.failure != (target, Failure::MissingLeaf7)).then_some(extended_features);
      let leaf1a_eax = (self.extended_features != 0).then_some(0x2000_0001);
      synthetic_profile(
        signature,
        leaf1_edx,
        thermal_features,
        leaf7_edx,
        leaf1a_eax,
      )
    }

    fn hybrid_core_type(&self) -> Option<u8> {
      assert_ne!(
        self.extended_features, 0,
        "legacy targets do not need leaf 1AH"
      );
      let target = self.current.get().number;
      if self.failure == (target, Failure::MissingCoreType) {
        None
      } else if self.failure == (target, Failure::UnknownCoreType) {
        Some(0x30)
      } else {
        Some(if self.performance_mask & (1 << target) != 0 {
          0x40
        } else {
          0x20
        })
      }
    }

    fn read_msr(&self, msr: u64) -> Option<u64> {
      let processor = self.current.get();
      self.calls.borrow_mut().push(if self.grouped {
        Call::ReadGroup(processor, msr)
      } else {
        Call::Read(processor.number, msr)
      });
      if processor.group == 1 {
        if self.fault_group_one && msr == IA32_THERM_STATUS {
          return None;
        }
        if self.move_group_one_after_target && msr == MSR_TEMPERATURE_TARGET {
          self.current.set(Processor {
            group: 0,
            number: processor.number,
          });
        }
      }
      match msr {
        MSR_TEMPERATURE_TARGET if self.failure != (processor.number, Failure::Target) => {
          Some(self.target_by_core_type[usize::from(processor.number != 0)])
        }
        IA32_THERM_STATUS if self.failure != (processor.number, Failure::Status) => {
          if self.failure == (processor.number, Failure::MovedAfterStatus) {
            self.current.set(Processor {
              group: 1,
              ..processor
            });
          }
          let status = self.status_word;
          Some(match self.failure {
            (number, Failure::InvalidStatus) if number == processor.number => {
              status & !(1 << 31)
            }
            (number, Failure::AmbiguousStatusBit) if number == processor.number => {
              status | (1 << 23)
            }
            _ => status,
          })
        }
        MSR_TEMPERATURE_TARGET | IA32_THERM_STATUS => None,
        _ => panic!("Core DTS must never read the package status MSR"),
      }
    }

    fn restore(&self, (number, previous): Self::PreviousAffinity) -> bool {
      self.calls.borrow_mut().push(Call::Restore(number));
      if self.failure == (number, Failure::Restore) {
        return false;
      }
      self.current.set(previous);
      true
    }
  }

  #[test]
  fn sapphire_rapids_requires_and_restores_the_explicit_baseline_between_groups() {
    let topology = synthetic_grouped_topology(vec![(0, 1), (1, 1)]);
    let baseline = Processor {
      group: 0,
      number: 0,
    };
    let other = Processor {
      group: 1,
      number: 0,
    };
    let profile = synthetic_legacy_profile(0x0008_06f8, 1, Some(0)).unwrap();
    let time = || Instant::now() + Duration::from_secs(1);

    let mut fixture = Fixture::grouped();
    fixture.singleton_failure = Some(1);
    assert_eq!(collect(profile, &topology, time(), &fixture), None);
    assert_eq!(*fixture.calls.borrow(), [Call::Singleton(baseline)]);

    for (restricted, moved) in [(true, false), (false, true)] {
      let mut fixture = Fixture::grouped();
      fixture.restrict_group_one = restricted;
      fixture.move_group_one_after_target = moved;
      let readings = collect(profile, &topology, time(), &fixture).unwrap();
      assert_eq!(readings[0].temperature_celsius, Some(58.0));
      assert_eq!(readings[1].temperature_celsius, None);
      assert_eq!(fixture.current_processor(), baseline);
      let calls = fixture.calls.borrow();
      assert_eq!(
        calls.contains(&Call::ReadGroup(other, MSR_TEMPERATURE_TARGET)),
        !restricted
      );
      assert!(!calls.contains(&Call::ReadGroup(other, IA32_THERM_STATUS)));
      assert!(
        calls
          .iter()
          .filter(|call| **call == Call::Singleton(baseline))
          .count()
          >= 2
      );
    }

    let mut fixture = Fixture::grouped();
    fixture.fault_group_one = true;
    fixture.singleton_failure = Some(3);
    assert_eq!(collect(profile, &topology, time(), &fixture), None);
    assert_eq!(
      *fixture.calls.borrow(),
      [
        Call::Singleton(baseline),
        Call::Pin(0),
        Call::ReadGroup(baseline, MSR_TEMPERATURE_TARGET),
        Call::ReadGroup(baseline, IA32_THERM_STATUS),
        Call::Singleton(baseline),
        Call::Pin(0),
        Call::ReadGroup(other, MSR_TEMPERATURE_TARGET),
        Call::ReadGroup(other, IA32_THERM_STATUS),
        Call::Singleton(baseline),
      ]
    );
  }

  #[test]
  fn hybrid_affinity_samples_one_representative_per_physical_core() {
    // Processor 1 is an SMT sibling of P-core 0. E-cores 2 and 3
    // remain separate physical core records.
    let topology = synthetic_topology(&[0b1000, 0b0011, 0b0100]);
    for signature in HYBRID_SIGNATURES {
      let fixture = Fixture::hybrid(signature, (u8::MAX, Failure::Pin));
      let readings = collect(
        CoreDtsProfile::HybridSignature(signature),
        &topology,
        Instant::now() + Duration::from_secs(1),
        &fixture,
      )
      .unwrap();
      assert_eq!(
        readings
          .iter()
          .map(|reading| (reading.logical_processor, reading.temperature_celsius))
          .collect::<Vec<_>>(),
        [(0, Some(58.0)), (2, Some(58.0)), (3, Some(58.0))]
      );
      let calls = fixture.calls.into_inner();
      for (index, representative) in [0, 2, 3].into_iter().enumerate() {
        assert_eq!(
          calls[index * 4..(index + 1) * 4],
          [
            Call::Pin(representative),
            Call::Read(representative, MSR_TEMPERATURE_TARGET),
            Call::Read(representative, IA32_THERM_STATUS),
            Call::Restore(representative),
          ]
        );
      }
      assert_eq!(calls.len(), 12);
    }
  }

  #[test]
  fn raptor_lake_u_q0_uses_the_exact_signature_and_reported_core_masks() {
    let signature = 0x000b_06a3;
    let profile = CoreDtsProfile::HybridSignature(signature);
    assert_eq!(
      synthetic_profile(signature, 0, 1, Some(HYBRID_CAPABILITY), None),
      Some(profile)
    );
    assert_eq!(synthetic_profile(signature, 0, 1, None, None), None);
    assert_eq!(
      synthetic_profile(0x000b_06a2, 0, 1, Some(HYBRID_CAPABILITY), None),
      Some(CoreDtsProfile::HybridSignature(0x000b_06a2))
    );
    for (status, expected) in [(0x8818_0a82, 76.0), (0x881b_0a82, 73.0)] {
      assert_eq!(
        decode_core_temperature(profile, 0x0364_0000, status),
        Some(expected)
      );
    }

    // This synthetic topology has only one P-core with SMT and one E-core.
    // Both remain eligible with package thermal management clear.
    let topology = synthetic_topology(&[0b0011, 0b0100]);
    let mut fixture = Fixture::hybrid(signature, (u8::MAX, Failure::Pin));
    fixture.thermal_features = 1;
    fixture.target_by_core_type = [0x0064_0000, 0x0364_007f];
    fixture.status_word = 0x8832_0000;
    let readings = collect(
      profile,
      &topology,
      Instant::now() + Duration::from_secs(1),
      &fixture,
    )
    .unwrap();
    assert_eq!(
      readings
        .iter()
        .map(|reading| (reading.logical_processor, reading.temperature_celsius))
        .collect::<Vec<_>>(),
      [(0, Some(50.0)), (2, Some(50.0))]
    );
    assert_eq!(
      fixture.calls.into_inner(),
      [
        Call::Pin(0),
        Call::Read(0, MSR_TEMPERATURE_TARGET),
        Call::Read(0, IA32_THERM_STATUS),
        Call::Restore(0),
        Call::Pin(2),
        Call::Read(2, MSR_TEMPERATURE_TARGET),
        Call::Read(2, IA32_THERM_STATUS),
        Call::Restore(2),
      ]
    );
  }

  #[test]
  fn lunar_lake_keeps_lp_e_core_identities_without_reading_their_msrs() {
    let topology = synthetic_topology(&[1, 2, 4, 8, 16, 32, 64, 128]);
    let profile = CoreDtsProfile::HybridSignature(0x000b_06d1);
    for failure in [
      Failure::Pin,
      Failure::MissingCoreType,
      Failure::DifferentSignature,
      Failure::Target,
    ] {
      let mut fixture = Fixture::hybrid(0x000b_06d1, (1, failure));
      fixture.thermal_features = 1;
      fixture.performance_mask = 0b0000_1111;
      fixture.current.set(Processor {
        group: 0,
        number: 7,
      });
      assert_eq!(fixture.hybrid_core_type(), Some(0x20));
      assert_eq!(fixture.profile(), Some(profile));
      fixture.target_by_core_type = [0x8564_0000, 0x0064_007f];
      let readings = collect(
        profile,
        &topology,
        Instant::now() + Duration::from_secs(1),
        &fixture,
      )
      .unwrap();
      assert_eq!(
        readings
          .iter()
          .map(|reading| (
            reading.processor_group,
            reading.logical_processor,
            reading.temperature_celsius
          ))
          .collect::<Vec<_>>(),
        [
          (0, 0, Some(58.0)),
          (0, 1, None),
          (0, 2, Some(58.0)),
          (0, 3, Some(58.0)),
          (0, 4, None),
          (0, 5, None),
          (0, 6, None),
          (0, 7, None),
        ]
      );
      let calls = fixture.calls.into_inner();
      assert!(!calls.iter().any(|call| matches!(
        call,
        Call::Read(4..=7, _) | Call::Read(1, IA32_THERM_STATUS)
      )));
      assert_eq!(
        calls
          .iter()
          .filter(|call| matches!(call, Call::Read(1, MSR_TEMPERATURE_TARGET)))
          .count(),
        usize::from(failure == Failure::Target)
      );
    }
  }

  #[test]
  fn tiger_lake_h_and_sapphire_rapids_follow_their_exact_status_width_rules() {
    // Cover both SMT and single-threaded core masks without a nominal core count.
    for masks in [[0b0011, 0b0100], [0b0001, 0b0100]] {
      let topology = synthetic_topology(&masks);
      for (signature, expected_first) in [(0x0008_06d1, None), (0x0008_06f8, Some(70.0))]
      {
        let mut fixture = Fixture::new((0, Failure::AmbiguousStatusBit));
        fixture.signature = signature;
        fixture.thermal_features = 1;
        fixture.status_word = 0x881e_0000;
        fixture.target_by_core_type = [0x0064_0000, 0x0464_0000];
        let readings = collect(
          fixture.profile().unwrap(),
          &topology,
          Instant::now() + Duration::from_secs(1),
          &fixture,
        )
        .unwrap();
        assert_eq!(
          readings
            .iter()
            .map(|reading| (reading.logical_processor, reading.temperature_celsius))
            .collect::<Vec<_>>(),
          [(0, expected_first), (2, Some(70.0))]
        );
        assert_eq!(
          fixture.calls.into_inner(),
          [
            Call::Pin(0),
            Call::Read(0, MSR_TEMPERATURE_TARGET),
            Call::Read(0, IA32_THERM_STATUS),
            Call::Restore(0),
            Call::Pin(2),
            Call::Read(2, MSR_TEMPERATURE_TARGET),
            Call::Read(2, IA32_THERM_STATUS),
            Call::Restore(2),
          ]
        );
      }
    }
  }

  #[test]
  fn tiger_lake_b1_and_raptor_lake_j0_reject_only_the_ambiguous_core_sample() {
    let topology = synthetic_topology(&[0b0011, 0b0100]);
    for (signature, extended_features, expected_first) in [
      (0x0008_06c1, 0, None),
      (0x000b_06a2, HYBRID_CAPABILITY, None),
      (0x0007_06e5, 0, Some(58.0)),
      (0x000c_0662, HYBRID_CAPABILITY, Some(58.0)),
    ] {
      let mut fixture = Fixture::new((0, Failure::AmbiguousStatusBit));
      fixture.signature = signature;
      fixture.extended_features = extended_features;
      fixture.thermal_features = 1;
      let profile = fixture.profile().unwrap();
      let readings = collect(
        profile,
        &topology,
        Instant::now() + Duration::from_secs(1),
        &fixture,
      )
      .unwrap();
      assert_eq!(
        readings
          .iter()
          .map(|reading| (reading.logical_processor, reading.temperature_celsius))
          .collect::<Vec<_>>(),
        [(0, expected_first), (2, Some(58.0))]
      );
    }
  }

  #[test]
  fn ambiguous_hybrid_status_rejects_only_the_affected_p_e_or_low_power_e_slot() {
    // The P-core has an SMT sibling. On Meteor Lake the last core models an
    // LP E-core, which reports the same type as a compute-tile E-core.
    let topology = synthetic_topology(&[0b0011, 0b0100, 0b1000]);
    for signature in [
      0x0009_0672,
      0x0009_06a3,
      0x000b_0671,
      0x000a_06a4,
      0x000b_06a3,
    ] {
      for affected in [0, 2, 3] {
        let mut fixture =
          Fixture::hybrid(signature, (affected, Failure::AmbiguousStatusBit));
        fixture.thermal_features = 1;
        fixture.status_word = 0x881e_0000;
        let readings = collect(
          fixture.profile().unwrap(),
          &topology,
          Instant::now() + Duration::from_secs(1),
          &fixture,
        )
        .unwrap();
        assert_eq!(
          readings
            .iter()
            .map(|reading| (
              reading.processor_group,
              reading.logical_processor,
              reading.temperature_celsius,
            ))
            .collect::<Vec<_>>(),
          [0, 2, 3].map(|processor| (
            0,
            processor,
            (processor != affected).then_some(70.0)
          )),
          "signature {signature:#x}, affected processor {affected}",
        );
        assert!(fixture.calls.borrow().contains(&Call::Restore(affected)));
      }
    }
  }

  #[test]
  fn alder_lake_mobile_uses_each_cores_tjmax_and_preserves_partial_results() {
    let topology = synthetic_topology(&[0b0011, 0b0100]);
    for (offset, failure, expected_e_core) in [
      (0, (u8::MAX, Failure::Pin), Some(63.0)),
      (10, (u8::MAX, Failure::Pin), Some(63.0)),
      (10, (2, Failure::InvalidStatus), None),
    ] {
      let mut fixture = Fixture::hybrid(0x0009_06a3, failure);
      fixture.target_by_core_type =
        [(100 << 16) | (offset << 24), (105 << 16) | (offset << 24)];
      let readings = collect(
        CoreDtsProfile::HybridSignature(0x0009_06a3),
        &topology,
        Instant::now() + Duration::from_secs(1),
        &fixture,
      )
      .unwrap();
      assert_eq!(
        readings
          .iter()
          .map(|reading| (reading.logical_processor, reading.temperature_celsius))
          .collect::<Vec<_>>(),
        [(0, Some(58.0)), (2, expected_e_core)]
      );
    }
  }

  #[test]
  fn meteor_lake_without_package_dts_keeps_separate_e_core_slots() {
    // Core 2 represents a compute-tile E-core and core 3 a low-power E-core.
    // Both advertise type 0x20, but each has a separate Windows core record.
    let topology = synthetic_topology(&[0b0011, 0b0100, 0b1000]);
    for (failure, expected_low_power_core) in [
      ((u8::MAX, Failure::Pin), Some(68.0)),
      ((3, Failure::MissingCoreType), None),
      ((3, Failure::InvalidStatus), None),
    ] {
      let mut fixture = Fixture::hybrid(0x000a_06a4, failure);
      fixture.thermal_features = 1;
      fixture.target_by_core_type = [110 << 16, (110 << 16) | (5 << 24)];
      let readings = collect(
        CoreDtsProfile::HybridSignature(0x000a_06a4),
        &topology,
        Instant::now() + Duration::from_secs(1),
        &fixture,
      )
      .unwrap();
      assert_eq!(
        readings
          .iter()
          .map(|reading| (reading.logical_processor, reading.temperature_celsius))
          .collect::<Vec<_>>(),
        [
          (0, Some(68.0)),
          (2, Some(68.0)),
          (3, expected_low_power_core)
        ]
      );
      if failure.1 == Failure::MissingCoreType {
        let calls = fixture.calls.into_inner();
        assert!(calls.contains(&Call::Restore(3)));
        assert!(!calls.iter().any(|call| matches!(call, Call::Read(3, _))));
      }
    }
  }

  #[test]
  fn hybrid_target_rechecks_signature_dts_flag_and_core_type_before_msr_reads() {
    let topology = synthetic_topology(&[0b0011, 0b0100, 0b1000]);
    for signature in HYBRID_SIGNATURES {
      for failure in [
        Failure::DifferentSignature,
        Failure::NoDts,
        Failure::NoHybridFlag,
        Failure::MissingCoreType,
        Failure::UnknownCoreType,
      ] {
        let fixture = Fixture::hybrid(signature, (2, failure));
        let readings = collect(
          CoreDtsProfile::HybridSignature(signature),
          &topology,
          Instant::now() + Duration::from_secs(1),
          &fixture,
        )
        .unwrap();
        assert_eq!(
          readings
            .iter()
            .map(|reading| (reading.logical_processor, reading.temperature_celsius))
            .collect::<Vec<_>>(),
          [(0, Some(58.0)), (2, None), (3, Some(58.0))]
        );
        let calls = fixture.calls.into_inner();
        assert!(calls.contains(&Call::Restore(2)));
        assert!(!calls.iter().any(|call| matches!(call, Call::Read(2, _))));
      }
    }
  }

  #[test]
  fn isolated_failures_preserve_the_slot_and_other_physical_cores() {
    let topology = synthetic_topology(&[0b1010, 0b0101]);
    for failure in [
      Failure::Pin,
      Failure::Target,
      Failure::Status,
      Failure::NoDts,
      Failure::MovedAfterStatus,
    ] {
      let fixture = Fixture::new((0, failure));
      let result = collect(
        LEGACY_PROFILE,
        &topology,
        Instant::now() + Duration::from_secs(1),
        &fixture,
      )
      .unwrap();
      assert_eq!(
        result,
        [
          CpuCoreTemperature {
            processor_group: 0,
            logical_processor: 0,
            temperature_celsius: None
          },
          CpuCoreTemperature {
            processor_group: 0,
            logical_processor: 1,
            temperature_celsius: Some(58.0)
          },
        ]
      );
      assert_eq!(
        fixture.current.get(),
        Processor {
          group: 0,
          number: 7
        }
      );
      let calls = fixture.calls.borrow();
      assert_eq!(calls.contains(&Call::Restore(0)), failure != Failure::Pin);
      assert!(calls.contains(&Call::Restore(1)));
      if matches!(failure, Failure::Pin | Failure::NoDts) {
        assert!(!calls.iter().any(|call| matches!(call, Call::Read(0, _))));
      }
    }
  }

  #[test]
  fn haswell_e_uses_windows_masks_without_consulting_cpuid_topology() {
    let signature = 0x0003_06f2;
    // The CPUID fixture asserts the queried leaves exclude 0BH, even though
    // it advertises a synthetic count that disagrees with this Windows topology.
    let profile = synthetic_legacy_profile(signature, 1, Some(0)).unwrap();
    let group = group_record(1, 0b1111);
    let package = processor_record(RelationProcessorPackage.0, 0, 0b1111);
    let first = processor_record(RelationProcessorCore.0, 0, 0b0101);
    let second = processor_record(RelationProcessorCore.0, 0, 0b1010);
    let topology = parse_topology(
      &[
        group.clone(),
        package.clone(),
        first.clone(),
        second.clone(),
      ]
      .concat(),
    )
    .unwrap();
    let mut fixture = Fixture::new((u8::MAX, Failure::Pin));
    fixture.signature = signature;
    fixture.thermal_features = 1;
    let readings = collect(
      profile,
      &topology,
      Instant::now() + Duration::from_secs(1),
      &fixture,
    )
    .unwrap();
    assert_eq!(
      readings
        .iter()
        .map(|reading| (reading.logical_processor, reading.temperature_celsius))
        .collect::<Vec<_>>(),
      [(0, Some(58.0)), (1, Some(58.0))]
    );
    let invalid = [
      [group.clone(), package.clone(), first.clone(), first.clone()].concat(),
      [
        group_record(2, 0b1111),
        package.clone(),
        first.clone(),
        second.clone(),
      ]
      .concat(),
      [group, package.clone(), package, first, second].concat(),
    ];
    for records in invalid {
      assert_eq!(parse_topology(&records), None);
    }
  }

  #[test]
  fn legacy_rejects_mismatched_stepping_or_read_failure_per_core() {
    let topology = synthetic_topology(&[0b0101, 0b1010]);
    for signature in NEW_LEGACY_SIGNATURES.into_iter().chain([0x0003_06e1]) {
      let profile = synthetic_legacy_profile(signature, 1, Some(0)).unwrap();
      for (failure, expected_calls) in [
        (Failure::DifferentSignature, Vec::new()),
        (Failure::WrongProcessorAfterPin, Vec::new()),
        (Failure::NoDts, Vec::new()),
        (Failure::Target, vec![MSR_TEMPERATURE_TARGET]),
        (
          Failure::Status,
          vec![MSR_TEMPERATURE_TARGET, IA32_THERM_STATUS],
        ),
        (
          Failure::InvalidStatus,
          vec![MSR_TEMPERATURE_TARGET, IA32_THERM_STATUS],
        ),
      ] {
        let mut fixture = Fixture::new((0, failure));
        fixture.signature = signature;
        fixture.thermal_features = 1;
        let results = collect(
          profile,
          &topology,
          Instant::now() + Duration::from_secs(1),
          &fixture,
        )
        .unwrap();
        assert_eq!(
          results
            .iter()
            .map(|reading| (reading.logical_processor, reading.temperature_celsius))
            .collect::<Vec<_>>(),
          [(0, None), (1, Some(58.0))]
        );
        let calls = fixture.calls.into_inner();
        assert!(calls.contains(&Call::Restore(0)));
        assert_eq!(
          calls
            .iter()
            .filter_map(|call| match call {
              Call::Read(0, msr) => Some(*msr),
              _ => None,
            })
            .collect::<Vec<_>>(),
          expected_calls
        );
      }
    }
  }

  #[test]
  fn gracemont_rechecks_capabilities_on_pinned_cores_and_keeps_valid_siblings() {
    let topology = synthetic_topology(&[1, 2, 4, 8]);
    for (failure, reads_on_core_zero) in [
      (None, 2),
      (Some(Failure::DifferentSignature), 0),
      (Some(Failure::NoThermalStatus), 0),
      (Some(Failure::NoDts), 0),
      (Some(Failure::MissingLeaf7), 0),
      (Some(Failure::UnexpectedHybridFlag), 0),
      (Some(Failure::Target), 1),
      (Some(Failure::Status), 2),
      (Some(Failure::InvalidStatus), 2),
    ] {
      let mut fixture =
        Fixture::new(failure.map_or((u8::MAX, Failure::Pin), |fault| (0, fault)));
      fixture.signature = 0x000b_06e0;
      fixture.thermal_features = 1;
      fixture.target_by_core_type = [0x9169_0000, 0x8069_0000];
      assert_eq!(fixture.profile(), Some(GRACEMONT_FIXTURE));
      let readings = collect(
        GRACEMONT_FIXTURE,
        &topology,
        Instant::now() + Duration::from_secs(1),
        &fixture,
      )
      .unwrap();
      assert_eq!(
        readings
          .iter()
          .map(|reading| (
            reading.processor_group,
            reading.logical_processor,
            reading.temperature_celsius,
          ))
          .collect::<Vec<_>>(),
        [
          (0, 0, failure.is_none().then_some(63.0)),
          (0, 1, Some(63.0)),
          (0, 2, Some(63.0)),
          (0, 3, Some(63.0)),
        ]
      );
      let calls = fixture.calls.into_inner();
      assert_eq!(
        calls
          .iter()
          .filter(|call| matches!(call, Call::Read(0, _)))
          .count(),
        reads_on_core_zero
      );
      assert!(calls.contains(&Call::Restore(0)));
    }
  }

  const ALDER_LAKE_S_H0_FIXTURE: CoreDtsProfile = CoreDtsProfile::Legacy {
    signature: 0x0009_0675,
    zero_offset_mask: 0,
  };

  // Spec cpu-intel-alder-lake-s-h0-dts-msr rev 1, Detection and the first,
  // second, fourth and fifth Acceptance fixtures. All CPUID words are synthetic.
  #[test]
  fn alder_lake_s_h0_requires_exact_nonhybrid_cpuid_with_thermal_status_and_dts() {
    let signature = 0x0009_0675;
    let thermal_status = 1 << 22;
    for ptm in [0, 1 << 6] {
      // Leaf 1AH is never requested, whether it reports zero or a core type,
      // or the maximum basic leaf stops at 07H.
      for leaf1a_eax in [None, Some(0), Some(0x4000_0000)] {
        assert_eq!(
          synthetic_profile(signature, thermal_status, ptm | 1, Some(0), leaf1a_eax),
          Some(ALDER_LAKE_S_H0_FIXTURE)
        );
      }
      for (leaf1, leaf6, leaf7) in [
        (thermal_status, ptm | 1, Some(HYBRID_CAPABILITY)),
        (thermal_status, ptm, Some(0)),
        (0, ptm | 1, Some(0)),
        // Maximum basic leaf below 07H.
        (thermal_status, ptm | 1, None),
      ] {
        assert_eq!(
          synthetic_profile(signature, leaf1, leaf6, leaf7, None),
          None
        );
      }
      // Near signatures, including the hybrid C0 die with its flag clear.
      for excluded in [
        0x0009_0672,
        0x0009_0674,
        0x0009_0676,
        0x0009_06a4,
        0x000b_06f2,
        0x000b_06f5,
      ] {
        assert_eq!(
          synthetic_profile(excluded, thermal_status, ptm | 1, Some(0), None),
          None,
          "signature {excluded:#x}"
        );
      }
    }
    assert_eq!(select_profile("AuthenticAMD", signature, 0x41, 0), None);
    // The hybrid gate keeps rejecting this signature with the flag set.
    assert_eq!(
      select_profile("GenuineIntel", signature, 0x41, HYBRID_CAPABILITY),
      None
    );
  }

  // Spec rev 1, Read procedure and decode step 4, Quirks (S6 G7400 and
  // i5-12500 register words) and the decode Acceptance fixtures.
  #[test]
  fn alder_lake_s_h0_uses_the_live_target_and_rejects_status_bit_23() {
    for (target, status, expected) in [
      // S6 observed pairs.
      (0x8064_1400, 0x883d_0000, Some(39.0)),
      (0x8064_1400, 0x8836_0000, Some(46.0)),
      (0x8064_1400, 0x8835_0000, Some(47.0)),
      // Synthetic: a TCC offset of 10 and a nonzero averaging window.
      (0x8a64_1400, 0x8832_0000, Some(50.0)),
      (0x8a64_147f, 0x8832_0000, Some(50.0)),
      // Synthetic: bit 23 set, then the same readout with bit 23 clear.
      (0x0064_0000, 0x889e_0000, None),
      (0x0064_0000, 0x881e_0000, Some(70.0)),
      // Synthetic: Reading Valid clear.
      (0x8064_1400, 0x083d_0000, None),
    ] {
      assert_eq!(
        decode_core_temperature(ALDER_LAKE_S_H0_FIXTURE, target, status),
        expected,
        "target {target:#x}, status {status:#x}"
      );
    }
    for (target, readout, expected) in [
      (50, 0, Some(50.0)),
      (120, 0, Some(120.0)),
      (0, 0, None),
      (49, 0, None),
      (121, 0, None),
      (100, 100, None),
      (100, 101, None),
    ] {
      assert_eq!(
        decode_core_temperature(
          ALDER_LAKE_S_H0_FIXTURE,
          target << 16,
          (1 << 31) | (readout << 16)
        ),
        expected,
        "target {target}, readout {readout}"
      );
    }
  }

  // Spec rev 1, first and third Acceptance fixtures: one target per Windows
  // core record, independent of the package thermal management bit.
  #[test]
  fn alder_lake_s_h0_samples_one_representative_per_windows_core_record() {
    for (core_masks, representatives) in [
      (
        vec![0b11, 0b11 << 2, 0b11 << 4, 0b11 << 6, 0b11 << 8, 0b11 << 10],
        vec![0, 2, 4, 6, 8, 10],
      ),
      (vec![0b1, 0b10], vec![0, 1]),
      (
        vec![0b11, 0b11 << 2, 0b11 << 4, 0b11 << 6],
        vec![0, 2, 4, 6],
      ),
    ] {
      let topology = synthetic_topology(&core_masks);
      for thermal_features in [1, 0x41] {
        let mut fixture = Fixture::new((u8::MAX, Failure::Pin));
        fixture.signature = 0x0009_0675;
        fixture.thermal_features = thermal_features;
        assert_eq!(fixture.profile(), Some(ALDER_LAKE_S_H0_FIXTURE));
        // The fixture panics on any MSR other than 0x1A2 and 0x19C.
        let readings = collect(
          ALDER_LAKE_S_H0_FIXTURE,
          &topology,
          Instant::now() + Duration::from_secs(1),
          &fixture,
        )
        .unwrap();
        assert_eq!(
          readings
            .iter()
            .map(|reading| (reading.logical_processor, reading.temperature_celsius))
            .collect::<Vec<_>>(),
          representatives
            .iter()
            .map(|&number| (number, Some(58.0)))
            .collect::<Vec<_>>()
        );
        let pinned = fixture
          .calls
          .into_inner()
          .into_iter()
          .filter_map(|call| match call {
            Call::Pin(number) => Some(number),
            _ => None,
          })
          .collect::<Vec<_>>();
        assert_eq!(pinned, representatives);
      }
    }
  }

  // Spec rev 1, sixth, ninth and tenth Acceptance fixtures: a pinned recheck
  // failure, a fault, a rejected field or a set bit 23 leaves only that core
  // unavailable.
  #[test]
  fn alder_lake_s_h0_rechecks_pinned_targets_and_keeps_valid_siblings() {
    let topology = synthetic_topology(&[0b0011, 0b1100, 0b11_0000]);
    for affected in [0, 2] {
      for (failure, affected_reads) in [
        (Failure::DifferentSignature, 0),
        (Failure::UnexpectedHybridFlag, 0),
        (Failure::NoDts, 0),
        (Failure::NoThermalStatus, 0),
        (Failure::MissingLeaf7, 0),
        (Failure::Target, 1),
        (Failure::Status, 2),
        (Failure::InvalidStatus, 2),
        (Failure::AmbiguousStatusBit, 2),
      ] {
        let mut fixture = Fixture::new((affected, failure));
        fixture.signature = 0x0009_0675;
        fixture.thermal_features = 1;
        fixture.status_word = 0x881e_0000;
        let readings = collect(
          ALDER_LAKE_S_H0_FIXTURE,
          &topology,
          Instant::now() + Duration::from_secs(1),
          &fixture,
        )
        .unwrap();
        assert_eq!(
          readings
            .iter()
            .map(|reading| (reading.logical_processor, reading.temperature_celsius))
            .collect::<Vec<_>>(),
          [0, 2, 4].map(|number| (number, (number != affected).then_some(70.0))),
          "affected {affected}"
        );
        let calls = fixture.calls.into_inner();
        assert_eq!(
          calls
            .iter()
            .filter(|call| matches!(call, Call::Read(number, _) if *number == affected))
            .count(),
          affected_reads
        );
        assert!(calls.contains(&Call::Restore(affected)));
      }
    }
  }

  // Spec rev 1, Detection (one active group and one package) and the last
  // Acceptance fixture.
  #[test]
  fn alder_lake_s_h0_rejects_multiple_groups_or_packages() {
    let two_groups = synthetic_grouped_topology(vec![(0, 1), (1, 1)]);
    assert!(!ALDER_LAKE_S_H0_FIXTURE.supports_topology(&two_groups));
    let mut fixture = Fixture::new((u8::MAX, Failure::Pin));
    fixture.signature = 0x0009_0675;
    fixture.thermal_features = 1;
    assert!(
      collect(
        ALDER_LAKE_S_H0_FIXTURE,
        &two_groups,
        Instant::now() + Duration::from_secs(1),
        &fixture,
      )
      .is_none()
    );
    assert!(fixture.calls.into_inner().is_empty());

    let two_packages = [
      group_record(1, 0b1111),
      processor_record(RelationProcessorPackage.0, 0, 0b0011),
      processor_record(RelationProcessorPackage.0, 0, 0b1100),
      processor_record(RelationProcessorCore.0, 0, 0b0011),
      processor_record(RelationProcessorCore.0, 0, 0b1100),
    ]
    .concat();
    assert_eq!(parse_topology(&two_packages), None);
  }

  // Exact-signature specs whose acceptance fixtures are pinned below. Each
  // entry is (spec, signature, leaf 07H EDX, rejects status bit 23), where the
  // spec is docs/specs/sensors/cpu-intel-<name>-dts-msr.md at that revision.
  const EXACT_DTS_SPECS: [(&str, u32, u32, bool); 9] = [
    ("coffee-lake-r0 rev 1", 0x0009_06ed, 0, false),
    ("comet-lake-q0 rev 1", 0x000a_0655, 0, false),
    ("kaby-lake-s rev 2", 0x0009_06e9, 0, false),
    ("skylake-desktop-ddr3 rev 1", 0x0005_06e3, 0, false),
    ("ice-lake-d1 rev 1", 0x0007_06e5, 0, false),
    ("tiger-lake-b1 rev 1", 0x0008_06c1, 0, true),
    (
      "raptor-lake-mobile rev 2",
      0x000b_06a2,
      HYBRID_CAPABILITY,
      true,
    ),
    (
      "raptor-lake-u-q0 rev 2",
      0x000b_06a3,
      HYBRID_CAPABILITY,
      true,
    ),
    ("lunar-lake rev 1", 0x000b_06d1, HYBRID_CAPABILITY, false),
  ];

  // Each spec's Detection table and its decode Acceptance fixtures (TCC offset
  // and averaging window independence, zero delta, target bounds, Reading
  // Valid, delta at least the target, and the bit-23 rule where the spec has
  // one). All words are synthetic.
  #[test]
  fn exact_intel_dts_specs_decode_their_acceptance_fixtures() {
    let valid = 1u64 << 31;
    for (spec, signature, extended_features, rejects_bit_23) in EXACT_DTS_SPECS {
      let expected_profile = if extended_features == 0 {
        CoreDtsProfile::Legacy {
          signature,
          zero_offset_mask: 0,
        }
      } else {
        CoreDtsProfile::HybridSignature(signature)
      };
      for ptm in [0, 1 << 6] {
        assert_eq!(
          synthetic_profile(signature, 0, ptm | 1, Some(extended_features), None),
          Some(expected_profile),
          "{spec}"
        );
        assert_eq!(
          synthetic_profile(signature, 0, ptm, Some(extended_features), None),
          None,
          "{spec}: core DTS clear"
        );
      }
      assert_eq!(
        select_profile("AuthenticAMD", signature, 1, extended_features),
        None,
        "{spec}: wrong vendor"
      );
      let profile = expected_profile;
      for offset in [0, 5, 10] {
        for averaging_window in [0, 0x7f] {
          let target = (offset << 24) | (100 << 16) | averaging_window;
          for (delta, expected) in [(30, 70.0), (42, 58.0), (50, 50.0), (0, 100.0)] {
            assert_eq!(
              decode_core_temperature(profile, target, valid | (delta << 16)),
              Some(expected),
              "{spec}: offset {offset}, delta {delta}"
            );
          }
        }
      }
      for (reference, delta, expected) in [
        (0, 0, None),
        (49, 0, None),
        (50, 0, Some(50.0)),
        (120, 0, Some(120.0)),
        (121, 0, None),
        (100, 100, None),
        (100, 101, None),
      ] {
        assert_eq!(
          decode_core_temperature(profile, reference << 16, valid | (delta << 16)),
          expected,
          "{spec}: target {reference}, delta {delta}"
        );
      }
      assert_eq!(
        decode_core_temperature(profile, 100 << 16, 30 << 16),
        None,
        "{spec}: Reading Valid clear"
      );
      // The synthetic bit-23 pair from the specs that carry the rule.
      assert_eq!(
        decode_core_temperature(profile, 0x0064_0000, 0x881e_0000),
        Some(70.0),
        "{spec}"
      );
      assert_eq!(
        decode_core_temperature(profile, 0x0064_0000, 0x889e_0000),
        (!rejects_bit_23).then_some(70.0),
        "{spec}: status bit 23"
      );
    }
  }

  // The observed register words in each spec's Quirks or Observed readback
  // section that the shared decode tests above do not already pin.
  #[test]
  fn exact_intel_dts_specs_decode_their_observed_register_words() {
    for (spec, signature, extended_features, target, status, expected) in [
      // Comet Lake-S Q0 rev 1, Quirks and safety: logical CPU 2 of S6.
      (
        "comet-lake-q0 rev 1",
        0x000a_0655,
        0,
        0x0064_1200,
        0x883c_0000,
        40.0,
      ),
      // Ice Lake D1 rev 1, Quirks: the i5 and i3 captures of S5.
      (
        "ice-lake-d1 rev 1",
        0x0007_06e5,
        0,
        0x0764_0000,
        0x8834_0002,
        48.0,
      ),
      (
        "ice-lake-d1 rev 1",
        0x0007_06e5,
        0,
        0x0064_0000,
        0x8835_0808,
        47.0,
      ),
      // Tiger Lake B1 rev 1, Quirks: logical CPU 2 of the i5-1135G7 capture.
      (
        "tiger-lake-b1 rev 1",
        0x0008_06c1,
        0,
        0x8064_0000,
        0x881f_8282,
        69.0,
      ),
      // Skylake desktop DDR3 rev 1, Observed readback: S6 cores 2 and 4.
      (
        "skylake-desktop-ddr3 rev 1",
        0x0005_06e3,
        0,
        0x0064_1400,
        0x8847_0008,
        29.0,
      ),
      (
        "skylake-desktop-ddr3 rev 1",
        0x0005_06e3,
        0,
        0x0064_1400,
        0x8840_0008,
        36.0,
      ),
      // Raptor Lake mobile J-0 rev 2, Quirks: P and E cores of both S5 captures.
      (
        "raptor-lake-mobile rev 2",
        0x000b_06a2,
        HYBRID_CAPABILITY,
        0x0364_0000,
        0x8832_2a82,
        50.0,
      ),
      (
        "raptor-lake-mobile rev 2",
        0x000b_06a2,
        HYBRID_CAPABILITY,
        0x0364_0000,
        0x8830_2a82,
        52.0,
      ),
      (
        "raptor-lake-mobile rev 2",
        0x000b_06a2,
        HYBRID_CAPABILITY,
        0x0d64_0000,
        0x883f_280a,
        37.0,
      ),
      (
        "raptor-lake-mobile rev 2",
        0x000b_06a2,
        HYBRID_CAPABILITY,
        0x0d64_0000,
        0x883a_280a,
        42.0,
      ),
      // Lunar Lake B0 rev 1, Quirks: the four P-core words of S5.
      (
        "lunar-lake rev 1",
        0x000b_06d1,
        HYBRID_CAPABILITY,
        0x8564_0000,
        0x882a_2800,
        58.0,
      ),
      (
        "lunar-lake rev 1",
        0x000b_06d1,
        HYBRID_CAPABILITY,
        0x8564_0000,
        0x881d_0000,
        71.0,
      ),
      (
        "lunar-lake rev 1",
        0x000b_06d1,
        HYBRID_CAPABILITY,
        0x8564_0000,
        0x882b_0000,
        57.0,
      ),
      (
        "lunar-lake rev 1",
        0x000b_06d1,
        HYBRID_CAPABILITY,
        0x8564_0000,
        0x8827_0000,
        61.0,
      ),
    ] {
      let profile =
        synthetic_profile(signature, 0, 1, Some(extended_features), None).unwrap();
      assert_eq!(
        decode_core_temperature(profile, target, status),
        Some(expected),
        "{spec}: target {target:#x}, status {status:#x}"
      );
    }
  }

  // The first Acceptance fixture of each non-hybrid spec: package thermal
  // management clear or set, one group and package, with and without SMT.
  // Only 0x1A2 and 0x19C are read, on one representative per physical core.
  #[test]
  fn exact_nonhybrid_dts_specs_read_only_the_two_msrs_on_each_representative() {
    for (spec, signature, extended_features, _) in EXACT_DTS_SPECS {
      if extended_features != 0 {
        continue;
      }
      for (core_masks, representatives) in [
        (vec![0b0011, 0b0100], vec![0, 2]),
        (vec![1, 2, 4, 8], vec![0, 1, 2, 3]),
      ] {
        let topology = synthetic_topology(&core_masks);
        for thermal_features in [1, 0x41] {
          let mut fixture = Fixture::new((u8::MAX, Failure::Pin));
          fixture.signature = signature;
          fixture.thermal_features = thermal_features;
          let profile = fixture.profile().unwrap();
          // The fixture panics on any MSR other than 0x1A2 and 0x19C.
          let readings = collect(
            profile,
            &topology,
            Instant::now() + Duration::from_secs(1),
            &fixture,
          )
          .unwrap();
          assert_eq!(
            readings
              .iter()
              .map(|reading| (reading.logical_processor, reading.temperature_celsius))
              .collect::<Vec<_>>(),
            representatives
              .iter()
              .map(|&number| (number, Some(58.0)))
              .collect::<Vec<_>>(),
            "{spec}"
          );
          assert_eq!(
            fixture.calls.into_inner(),
            representatives
              .iter()
              .flat_map(|&number| [
                Call::Pin(number),
                Call::Read(number, MSR_TEMPERATURE_TARGET),
                Call::Read(number, IA32_THERM_STATUS),
                Call::Restore(number),
              ])
              .collect::<Vec<_>>(),
            "{spec}"
          );
        }
      }
    }
  }

  // Kaby Lake-S rev 2 and Skylake desktop DDR3 rev 1, Detection (the
  // non-hybrid check repeated on each representative): a pinned core that
  // reports the hybrid flag, or on Kaby Lake lacks leaf 07H, is skipped before
  // either MSR and its sibling keeps its reading.
  #[test]
  fn board_gated_desktop_specs_recheck_the_nonhybrid_flag_on_pinned_cores() {
    let topology = synthetic_topology(&[0b0101, 0b1010]);
    for (signature, failures) in [
      (
        0x0009_06e9,
        &[Failure::UnexpectedHybridFlag, Failure::MissingLeaf7][..],
      ),
      (0x0005_06e3, &[Failure::UnexpectedHybridFlag][..]),
    ] {
      for &failure in failures {
        let mut fixture = Fixture::new((0, failure));
        fixture.signature = signature;
        fixture.thermal_features = 1;
        let profile = synthetic_legacy_profile(signature, 1, Some(0)).unwrap();
        let readings = collect(
          profile,
          &topology,
          Instant::now() + Duration::from_secs(1),
          &fixture,
        )
        .unwrap();
        assert_eq!(
          readings
            .iter()
            .map(|reading| (reading.logical_processor, reading.temperature_celsius))
            .collect::<Vec<_>>(),
          [(0, None), (1, Some(58.0))],
          "signature {signature:#x}"
        );
        let calls = fixture.calls.into_inner();
        assert!(calls.contains(&Call::Restore(0)));
        assert!(!calls.iter().any(|call| matches!(call, Call::Read(0, _))));
      }
    }
  }

  #[test]
  fn skylake_u_y_keeps_physical_core_slots_and_checks_each_pinned_representative() {
    let topology = synthetic_topology(&[0b0011, 0b1100]);
    for (failure, second_core_reads) in [
      (None, 2),
      (Some(Failure::DifferentSignature), 0),
      (Some(Failure::NoDts), 0),
      (Some(Failure::UnexpectedHybridFlag), 0),
      (Some(Failure::Target), 1),
      (Some(Failure::Status), 2),
      (Some(Failure::InvalidStatus), 2),
    ] {
      let mut fixture =
        Fixture::new(failure.map_or((u8::MAX, Failure::Pin), |fault| (2, fault)));
      fixture.signature = 0x0004_06e3;
      fixture.thermal_features = 1;
      fixture.target_by_core_type = [0x0364_0000, 0x8a6e_0080];

      let readings = collect(
        SKYLAKE_FIXTURE,
        &topology,
        Instant::now() + Duration::from_secs(1),
        &fixture,
      )
      .unwrap();
      assert_eq!(
        readings
          .iter()
          .map(|reading| (
            reading.processor_group,
            reading.logical_processor,
            reading.temperature_celsius
          ))
          .collect::<Vec<_>>(),
        [
          (0, 0, Some(58.0)),
          (0, 2, failure.is_none().then_some(68.0))
        ]
      );
      let calls = fixture.calls.into_inner();
      assert_eq!(
        calls
          .iter()
          .filter_map(|call| match call {
            Call::Pin(number) => Some(*number),
            _ => None,
          })
          .collect::<Vec<_>>(),
        [0, 2]
      );
      assert_eq!(
        calls
          .iter()
          .filter(|call| matches!(call, Call::Read(2, _)))
          .count(),
        second_core_reads
      );
      assert!(calls.contains(&Call::Restore(2)));
    }
  }

  #[test]
  fn restore_failure_discards_previous_slots_and_stops_the_pass() {
    let topology = synthetic_topology(&[0b001001, 0b010010, 0b100100]);
    let fixture = Fixture::new((1, Failure::Restore));
    assert!(
      collect(
        LEGACY_PROFILE,
        &topology,
        Instant::now() + Duration::from_secs(1),
        &fixture
      )
      .is_none()
    );
    assert_eq!(
      fixture.calls.into_inner(),
      [
        Call::Pin(0),
        Call::Read(0, MSR_TEMPERATURE_TARGET),
        Call::Read(0, IA32_THERM_STATUS),
        Call::Restore(0),
        Call::Pin(1),
        Call::Read(1, MSR_TEMPERATURE_TARGET),
        Call::Read(1, IA32_THERM_STATUS),
        Call::Restore(1),
      ]
    );
  }

  #[test]
  fn expired_pass_does_not_pin_or_read_any_processor() {
    let fixture = Fixture::new((0, Failure::Restore));
    assert!(
      collect(
        LEGACY_PROFILE,
        &synthetic_topology(&[1]),
        Instant::now(),
        &fixture
      )
      .is_none()
    );
    assert!(fixture.calls.into_inner().is_empty());
  }

  #[test]
  fn arrow_lake_uses_the_exact_signature_and_basic_cpuid_leaves() {
    let profile = CoreDtsProfile::HybridSignature(0x000c_0662);
    for (maximum_leaf, thermal_features, missing_leaf, expected) in [
      (0x1a, 1, None, Some(profile)),
      (0x1f, 0x41, None, Some(profile)),
      (0x19, 0x41, None, None),
      (0x1a, 0x41, Some(1), None),
      (0x1a, 0x41, Some(6), None),
      (0x1a, 0x41, Some(7), None),
    ] {
      let actual = profile_from_cpuid(|leaf| {
        if missing_leaf == Some(leaf) {
          return None;
        }
        let (eax, ebx, ecx, edx) = match leaf {
          0 => (
            maximum_leaf,
            u32::from_le_bytes(*b"Genu"),
            u32::from_le_bytes(*b"ntel"),
            u32::from_le_bytes(*b"ineI"),
          ),
          1 => (0x000c_0662, 0, 0, 0),
          6 => (thermal_features, 0, 0, 0),
          7 => (0, 0, 0, HYBRID_CAPABILITY),
          _ => panic!("Arrow Lake discovery only requests the required basic leaves"),
        };
        Some(CpuidLeaf { eax, ebx, ecx, edx })
      });
      assert_eq!(actual, expected);
    }

    for (vendor, signature, thermal_features, extended_features) in [
      ("AuthenticAMD", 0x000c_0662, 0x41, HYBRID_CAPABILITY),
      ("GenuineIntel", 0x000c_0661, 0x41, HYBRID_CAPABILITY),
      ("GenuineIntel", 0x000c_0664, 0x41, HYBRID_CAPABILITY),
      ("GenuineIntel", 0x000c_0652, 0x41, HYBRID_CAPABILITY),
      ("GenuineIntel", 0x000c_0662, 0x40, HYBRID_CAPABILITY),
      ("GenuineIntel", 0x000c_0662, 0x41, 0),
    ] {
      assert_eq!(
        select_profile(vendor, signature, thermal_features, extended_features),
        None
      );
    }
  }

  #[test]
  fn arrow_lake_uses_calibrated_tjmax_and_valid_delta() {
    let profile = CoreDtsProfile::HybridSignature(0x000c_0662);
    let valid = 1 << 31;
    for target in [0x0069_1400, 0x8269_0000] {
      assert_eq!(
        decode_core_temperature(profile, target, 0x8835_2800),
        Some(52.0)
      );
      assert_eq!(decode_core_temperature(profile, target, valid), Some(105.0));
    }
    for (target, expected) in [
      (49, None),
      (50, Some(50.0)),
      (120, Some(120.0)),
      (121, None),
    ] {
      assert_eq!(
        decode_core_temperature(profile, target << 16, valid),
        expected
      );
    }
    assert_eq!(decode_core_temperature(profile, 105 << 16, 53 << 16), None);
    assert_eq!(
      decode_core_temperature(profile, 105 << 16, valid | (105 << 16)),
      None
    );
  }

  #[test]
  fn arrow_lake_retains_the_eligible_core_when_its_sibling_is_unavailable() {
    let profile = CoreDtsProfile::HybridSignature(0x000c_0662);
    let topology = synthetic_topology(&[0b0001, 0b0100]);
    for (failure, expected_e_core, should_read) in [
      ((u8::MAX, Failure::Pin), Some(63.0), true),
      ((2, Failure::DifferentSignature), None, false),
      ((2, Failure::NoDts), None, false),
      ((2, Failure::NoHybridFlag), None, false),
      ((2, Failure::MissingCoreType), None, false),
      ((2, Failure::UnknownCoreType), None, false),
      ((2, Failure::Status), None, true),
      ((2, Failure::InvalidStatus), None, true),
      ((2, Failure::MovedAfterStatus), None, true),
    ] {
      let mut fixture = Fixture::hybrid(0x000c_0662, failure);
      fixture.target_by_core_type = [0x0069_1400, 0x8269_0000];
      let readings = collect(
        profile,
        &topology,
        Instant::now() + Duration::from_secs(1),
        &fixture,
      )
      .unwrap();
      assert_eq!(
        readings
          .iter()
          .map(|reading| (reading.logical_processor, reading.temperature_celsius))
          .collect::<Vec<_>>(),
        [(0, Some(63.0)), (2, expected_e_core)]
      );
      let calls = fixture.calls.into_inner();
      assert!(calls.contains(&Call::Restore(2)));
      assert_eq!(
        calls.iter().any(|call| matches!(call, Call::Read(2, _))),
        should_read
      );
    }
  }
}
