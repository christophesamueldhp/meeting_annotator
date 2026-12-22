use std::collections::BTreeMap;
use std::ffi::{CStr, c_void};
use std::mem::MaybeUninit;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

use anyhow::{Result, anyhow, ensure};
use objc2_core_audio::{
    AudioDeviceCreateIOProcID, AudioDeviceDestroyIOProcID, AudioDeviceIOProcID, AudioDeviceStart,
    AudioDeviceStop, AudioHardwareCreateAggregateDevice, AudioHardwareCreateProcessTap,
    AudioHardwareDestroyAggregateDevice, AudioHardwareDestroyProcessTap,
    AudioObjectAddPropertyListener, AudioObjectGetPropertyData, AudioObjectID,
    AudioObjectIsPropertySettable, AudioObjectPropertyAddress, AudioObjectRemovePropertyListener,
    AudioObjectSetPropertyData, CATapDescription, CATapMuteBehavior,
    kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceNameKey,
    kAudioAggregateDeviceTapAutoStartKey, kAudioAggregateDeviceTapListKey,
    kAudioAggregateDeviceUIDKey, kAudioDevicePermissionsError, kAudioDevicePropertyMute,
    kAudioDevicePropertyNominalSampleRate, kAudioDevicePropertyVolumeScalar,
    kAudioHardwareNotRunningError, kAudioHardwarePropertyDefaultInputDevice,
    kAudioHardwarePropertyTranslatePIDToProcessObject, kAudioHardwarePropertyTranslateUIDToDevice,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal,
    kAudioObjectPropertyScopeInput, kAudioObjectSystemObject, kAudioSubTapDriftCompensationKey,
    kAudioSubTapUIDKey, kAudioTapPropertyFormat,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp,
    kAudioFormatFlagIsBigEndian, kAudioFormatFlagIsFloat, kAudioFormatFlagIsPacked,
    kAudioFormatFlagIsSignedInteger, kAudioFormatLinearPCM,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSNumber, NSObject, NSOperatingSystemVersion, NSProcessInfo, NSString,
    NSUUID,
};

use crate::recorder::{AudioInput, SYSTEM_PERMISSION_DENIED};

const NAME: &str = "Meeting Annotator";
static NEXT_LISTENER: AtomicUsize = AtomicUsize::new(1);
static FORMAT_LISTENERS: Mutex<BTreeMap<usize, Arc<TapCallback>>> = Mutex::new(BTreeMap::new());

type Destroy = unsafe extern "C-unwind" fn(AudioObjectID) -> i32;

struct AudioObject {
    id: AudioObjectID,
    destroy: Destroy,
}

impl Drop for AudioObject {
    fn drop(&mut self) {
        if unsafe { (self.destroy)(self.id) } != 0 {
            crate::log::warn("could not release a Core Audio capture object");
        }
    }
}

pub(crate) struct Tap {
    aggregate: AudioObject,
    source: AudioObject,
    pub(crate) sample_rate: u32,
    pcm: Pcm,
}

pub(crate) struct TapStream {
    tap: Tap,
    io_proc: AudioDeviceIOProcID,
    _sender: Arc<AudioInput>,
    callback: Option<Arc<TapCallback>>,
    listener_id: usize,
    listeners: Vec<(AudioObjectID, u32)>,
}

struct TapCallback {
    sender: Weak<AudioInput>,
    format: AtomicU64,
    tap_id: Mutex<Option<AudioObjectID>>,
}

impl TapCallback {
    fn refresh_format(&self) -> Result<()> {
        self.refresh_format_with(read_tap_format)
    }

    fn refresh_format_with(
        &self,
        read: impl FnOnce(AudioObjectID) -> Result<(u32, Pcm)>,
    ) -> Result<()> {
        let tap = crate::lock(&self.tap_id);
        if let Some(id) = *tap {
            match read(id) {
                Ok((rate, pcm)) => {
                    self.format.store(pcm.pack(rate), Ordering::Relaxed);
                }
                Err(error) => {
                    crate::log::warn(&format!(
                        "keeping previous Core Audio tap format after read error: {error}"
                    ));
                    return Err(error);
                }
            }
        }
        Ok(())
    }
}

impl Tap {
    pub(crate) fn open(device_uid: Option<&str>) -> Result<Self> {
        ensure!(
            NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(
                NSOperatingSystemVersion {
                    majorVersion: 14,
                    minorVersion: 2,
                    patchVersion: 0,
                }
            ),
            "System audio recording requires macOS 14.2 or later."
        );
        let description = unsafe { CATapDescription::new() };
        let process = current_audio_process();
        if process.is_none() {
            crate::log::warn("Core Audio could not exclude this app from system audio capture");
        }
        configure(&description, process, device_uid);
        let uuid = NSUUID::UUID();
        unsafe { description.setUUID(&uuid) };
        let mut id = 0;
        check(
            unsafe { AudioHardwareCreateProcessTap(Some(&description), &mut id) },
            "create process tap",
        )?;
        let tap = AudioObject {
            id,
            destroy: AudioHardwareDestroyProcessTap,
        };
        let (sample_rate, pcm) = read_tap_format(tap.id)?;

        let uid = uuid.UUIDString();
        let enabled = NSNumber::numberWithBool(true);
        let sub_tap = dictionary(
            &[kAudioSubTapUIDKey, kAudioSubTapDriftCompensationKey],
            &[&*uid, &*enabled],
        );
        let taps = NSArray::from_slice(&[sub_tap.as_ref()]);
        let name = NSString::from_str(NAME);
        let aggregate_uid = NSString::from_str(&format!("com.meetingannotator.desktop.tap.{uid}"));
        let properties = dictionary(
            &[
                kAudioAggregateDeviceNameKey,
                kAudioAggregateDeviceUIDKey,
                kAudioAggregateDeviceTapListKey,
                kAudioAggregateDeviceTapAutoStartKey,
                kAudioAggregateDeviceIsPrivateKey,
            ],
            &[&*name, &*aggregate_uid, &*taps, &*enabled, &*enabled],
        );
        let mut id = 0;
        check(
            // NSDictionary and CFDictionary are toll-free bridged.
            unsafe {
                AudioHardwareCreateAggregateDevice(
                    &*std::ptr::from_ref(properties.as_ref()).cast(),
                    NonNull::from(&mut id),
                )
            },
            "create private aggregate input",
        )?;
        Ok(Self {
            aggregate: AudioObject {
                id,
                destroy: AudioHardwareDestroyAggregateDevice,
            },
            source: tap,
            sample_rate,
            pcm,
        })
    }

    pub(crate) fn start(self, sender: AudioInput) -> Result<TapStream> {
        let sender = Arc::new(sender);
        let callback = Arc::new(TapCallback {
            sender: Arc::downgrade(&sender),
            format: AtomicU64::new(self.pcm.pack(self.sample_rate)),
            tap_id: Mutex::new(Some(self.source.id)),
        });
        let mut io_proc = None;
        check(
            unsafe {
                AudioDeviceCreateIOProcID(
                    self.aggregate.id,
                    Some(receive_audio),
                    std::ptr::from_ref(callback.as_ref()).cast_mut().cast(),
                    NonNull::from(&mut io_proc),
                )
            },
            "register system audio callback",
        )?;
        let listener_id = NEXT_LISTENER.fetch_add(1, Ordering::Relaxed);
        let mut stream = TapStream {
            tap: self,
            io_proc,
            _sender: sender,
            callback: Some(Arc::clone(&callback)),
            listener_id,
            listeners: Vec::new(),
        };
        crate::lock(&FORMAT_LISTENERS).insert(listener_id, Arc::clone(&callback));
        for (id, selector) in [
            (stream.tap.source.id, kAudioTapPropertyFormat),
            (
                stream.tap.aggregate.id,
                kAudioDevicePropertyNominalSampleRate,
            ),
        ] {
            check(
                unsafe {
                    AudioObjectAddPropertyListener(
                        id,
                        NonNull::from(&property_address(selector)),
                        Some(format_changed),
                        listener_context(listener_id),
                    )
                },
                "register system audio format listener",
            )?;
            stream.listeners.push((id, selector));
        }
        callback.refresh_format()?;
        check(
            unsafe { AudioDeviceStart(stream.tap.aggregate.id, io_proc) },
            "start system audio input",
        )?;
        Ok(stream)
    }
}

impl Drop for TapStream {
    fn drop(&mut self) {
        let device = self.tap.aggregate.id;
        unsafe { AudioDeviceStop(device, self.io_proc) };
        for &(id, selector) in &self.listeners {
            let status = unsafe {
                AudioObjectRemovePropertyListener(
                    id,
                    NonNull::from(&property_address(selector)),
                    Some(format_changed),
                    listener_context(self.listener_id),
                )
            };
            if status != 0 {
                crate::log::warn(&format!(
                    "could not remove the Core Audio format listener (status {status})"
                ));
            }
        }
        let callback = crate::lock(&FORMAT_LISTENERS).remove(&self.listener_id);
        if let Some(callback) = callback {
            crate::lock(&callback.tap_id).take();
        }
        unsafe {
            if AudioDeviceDestroyIOProcID(device, self.io_proc) != 0 {
                // Core Audio may still hold the callback pointer if unregistering fails.
                std::mem::forget(self.callback.take());
                crate::log::warn("could not unregister the Core Audio capture callback");
            }
        }
    }
}

fn listener_context(id: usize) -> *mut c_void {
    // Core Audio can deliver an already queued notification after listener removal.
    std::ptr::without_provenance_mut(id)
}

unsafe extern "C-unwind" fn format_changed(
    _: AudioObjectID,
    _: u32,
    _: NonNull<AudioObjectPropertyAddress>,
    context: *mut c_void,
) -> i32 {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let callback = crate::lock(&FORMAT_LISTENERS).get(&context.addr()).cloned();
        if let Some(callback) = callback
            && let Err(error) = callback.refresh_format()
        {
            crate::log::warn(&format!(
                "could not update the Core Audio tap format: {error}"
            ));
        }
    }));
    0
}

fn configure(
    description: &CATapDescription,
    process: Option<AudioObjectID>,
    device_uid: Option<&str>,
) {
    let processes: Vec<_> = process
        .into_iter()
        .map(NSNumber::numberWithUnsignedInt)
        .collect();
    let processes = NSArray::from_retained_slice(&processes);
    unsafe {
        description.setName(&NSString::from_str(NAME));
        description.setProcesses(&processes);
        description.setExclusive(true);
        description.setPrivate(true);
        description.setMuteBehavior(CATapMuteBehavior::Unmuted);
        if let Some(uid) = device_uid {
            description.setDeviceUID(Some(&NSString::from_str(uid)));
            description.setStream(Some(&NSNumber::numberWithInt(0)));
        } else {
            description.setMixdown(true);
            description.setMono(true);
        }
    }
}

fn dictionary(
    keys: &[&CStr],
    values: &[&NSObject],
) -> impl AsRef<NSDictionary<NSString, NSObject>> + use<> {
    let keys: Vec<_> = keys
        .iter()
        .map(|key| NSString::from_str(key.to_str().expect("Core Audio key is ASCII")))
        .collect();
    let keys: Vec<_> = keys.iter().map(|key| &**key).collect();
    NSDictionary::from_slices(&keys, values)
}

fn current_audio_process() -> Option<AudioObjectID> {
    let pid = i32::try_from(std::process::id()).ok()?;
    let id = unsafe {
        property(
            kAudioObjectSystemObject as AudioObjectID,
            kAudioHardwarePropertyTranslatePIDToProcessObject,
            Some(&pid),
        )
    }
    .ok()?;
    (id != 0).then_some(id)
}

unsafe fn property<T, Q>(
    object: AudioObjectID,
    selector: u32,
    qualifier: Option<&Q>,
) -> std::result::Result<T, i32> {
    unsafe { property_at(object, property_address(selector), qualifier) }
}

unsafe fn property_at<T, Q>(
    object: AudioObjectID,
    address: AudioObjectPropertyAddress,
    qualifier: Option<&Q>,
) -> std::result::Result<T, i32> {
    let mut data = MaybeUninit::<T>::uninit();
    let mut size = size_of::<T>() as u32;
    let (qualifier_size, qualifier) = qualifier.map_or((0, std::ptr::null()), |q| {
        (size_of::<Q>() as u32, std::ptr::from_ref(q).cast())
    });
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            qualifier_size,
            qualifier,
            NonNull::from(&mut size),
            NonNull::new(data.as_mut_ptr())
                .expect("non-null output")
                .cast(),
        )
    };
    if status != 0 {
        return Err(status);
    }
    if size as usize != size_of::<T>() {
        return Err(objc2_core_audio::kAudioHardwareBadPropertySizeError);
    }
    Ok(unsafe { data.assume_init() })
}

unsafe fn set_property_at<T>(
    object: AudioObjectID,
    address: AudioObjectPropertyAddress,
    value: &T,
) -> std::result::Result<(), i32> {
    let status = unsafe {
        AudioObjectSetPropertyData(
            object,
            NonNull::from(&address),
            0,
            std::ptr::null(),
            size_of::<T>() as u32,
            NonNull::from(value).cast(),
        )
    };
    if status == 0 { Ok(()) } else { Err(status) }
}

unsafe fn is_property_settable(object: AudioObjectID, address: AudioObjectPropertyAddress) -> bool {
    let mut settable: u8 = 0;
    let status = unsafe {
        AudioObjectIsPropertySettable(
            object,
            NonNull::from(&address),
            NonNull::from(&mut settable),
        )
    };
    status == 0 && settable != 0
}

fn input_mute_address(element: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: kAudioDevicePropertyMute,
        mScope: kAudioObjectPropertyScopeInput,
        mElement: element,
    }
}

fn unmute_elements(
    restores: &mut Vec<(u32, u32)>,
    mut read_mute: impl FnMut(u32) -> Option<u32>,
    mut is_settable: impl FnMut(u32) -> bool,
    mut write_mute: impl FnMut(u32, u32) -> bool,
) {
    // macOS corespeechd sets kAudioDevicePropertyMute on the built-in mic while idle; AUHAL streams do not clear it.
    for element in [kAudioObjectPropertyElementMain, 1] {
        if let Some(previous) = read_mute(element)
            && previous != 0
            && is_settable(element)
            && write_mute(element, 0)
            && !restores.iter().any(|&(el, _)| el == element)
        {
            restores.push((element, previous));
        }
    }
}

pub(crate) struct InputUnmuteGuard {
    device_id: AudioObjectID,
    restores: Vec<(u32, u32)>,
}

impl InputUnmuteGuard {
    pub(crate) fn acquire(device_uid: Option<&str>) -> Option<Self> {
        let device_id = input_device_id(device_uid)?;
        let mut guard = Self {
            device_id,
            restores: Vec::new(),
        };
        guard.ensure_unmuted();
        Some(guard)
    }

    pub(crate) fn ensure_unmuted(&mut self) {
        let device_id = self.device_id;
        unmute_elements(
            &mut self.restores,
            |element| unsafe {
                property_at::<u32, i32>(device_id, input_mute_address(element), None).ok()
            },
            |element| unsafe { is_property_settable(device_id, input_mute_address(element)) },
            |element, value| unsafe {
                set_property_at(device_id, input_mute_address(element), &value).is_ok()
            },
        );
    }
}

impl Drop for InputUnmuteGuard {
    fn drop(&mut self) {
        for &(element, previous) in self.restores.iter().rev() {
            let address = input_mute_address(element);
            if unsafe { set_property_at(self.device_id, address, &previous) }.is_err() {
                crate::log::warn("could not restore Core Audio input mute state");
            }
        }
    }
}

pub(crate) fn is_input_muted(device_uid: Option<&str>) -> bool {
    let Some(device_id) = input_device_id(device_uid) else {
        return false;
    };
    for element in [kAudioObjectPropertyElementMain, 1] {
        let muted =
            unsafe { property_at::<u32, i32>(device_id, input_mute_address(element), None) };
        if muted.is_ok_and(|value| value != 0) {
            return true;
        }
        let volume = unsafe {
            property_at::<f32, i32>(
                device_id,
                AudioObjectPropertyAddress {
                    mSelector: kAudioDevicePropertyVolumeScalar,
                    mScope: kAudioObjectPropertyScopeInput,
                    mElement: element,
                },
                None,
            )
        };
        if volume.is_ok_and(|value| value <= 0.0) {
            return true;
        }
    }
    false
}

fn input_device_id(device_uid: Option<&str>) -> Option<AudioObjectID> {
    resolve_input_device_id(
        device_uid,
        |uid| {
            let uid = NSString::from_str(uid);
            let uid_ptr: *const NSString = &*uid;
            unsafe {
                property::<AudioObjectID, *const NSString>(
                    kAudioObjectSystemObject as AudioObjectID,
                    kAudioHardwarePropertyTranslateUIDToDevice,
                    Some(&uid_ptr),
                )
            }
            .ok()
        },
        || {
            unsafe {
                property::<AudioObjectID, i32>(
                    kAudioObjectSystemObject as AudioObjectID,
                    kAudioHardwarePropertyDefaultInputDevice,
                    None,
                )
            }
            .ok()
        },
    )
}

fn resolve_input_device_id(
    device_uid: Option<&str>,
    translate_uid: impl FnOnce(&str) -> Option<AudioObjectID>,
    default_input: impl FnOnce() -> Option<AudioObjectID>,
) -> Option<AudioObjectID> {
    let id = match device_uid {
        Some(uid) => translate_uid(uid)?,
        None => default_input()?,
    };
    (id != 0).then_some(id)
}

fn property_address(selector: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

fn read_tap_format(id: AudioObjectID) -> Result<(u32, Pcm)> {
    let format = unsafe { property(id, kAudioTapPropertyFormat, None::<&i32>) }
        .map_err(|status| audio_error(status, "read tap format"))?;
    capture_format(&format)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pcm {
    Float32 = 1,
    Signed16,
    Signed32,
}

impl Pcm {
    fn pack(self, sample_rate: u32) -> u64 {
        (u64::from(self as u32) << 32) | u64::from(sample_rate)
    }

    fn unpack(format: u64) -> Option<(u32, Self)> {
        let pcm = match format >> 32 {
            1 => Self::Float32,
            2 => Self::Signed16,
            3 => Self::Signed32,
            _ => return None,
        };
        Some((format as u32, pcm))
    }

    #[cfg(test)]
    unsafe fn downmix(self, buffers: &[AudioBuffer]) -> Vec<f32> {
        let mut out = Vec::new();
        unsafe { self.downmix_into(buffers, &mut out) };
        out
    }

    unsafe fn downmix_into(self, buffers: &[AudioBuffer], out: &mut Vec<f32>) {
        unsafe {
            match self {
                Self::Float32 => mono_audio_into(buffers, out, |sample: f32| sample),
                Self::Signed16 => {
                    mono_audio_into(buffers, out, |sample: i16| f32::from(sample) / 32_768.0)
                }
                Self::Signed32 => mono_audio_into(buffers, out, |sample: i32| {
                    sample as f32 / 2_147_483_648.0
                }),
            }
        }
    }
}

fn capture_format(format: &AudioStreamBasicDescription) -> Result<(u32, Pcm)> {
    let flags = format.mFormatFlags;
    let native_endian = (flags & kAudioFormatFlagIsBigEndian != 0) == cfg!(target_endian = "big");
    ensure!(
        format.mFormatID == kAudioFormatLinearPCM
            && flags & kAudioFormatFlagIsPacked != 0
            && native_endian
            && format.mChannelsPerFrame != 0
            && (1.0..=f64::from(u32::MAX)).contains(&format.mSampleRate),
        "Unsupported Core Audio system capture format."
    );
    let pcm = match (
        flags & kAudioFormatFlagIsFloat != 0,
        flags & kAudioFormatFlagIsSignedInteger != 0,
        format.mBitsPerChannel,
    ) {
        (true, false, 32) => Pcm::Float32,
        (false, true, 16) => Pcm::Signed16,
        (false, true, 32) => Pcm::Signed32,
        _ => anyhow::bail!("Unsupported Core Audio system capture sample format."),
    };
    Ok((format.mSampleRate.round() as u32, pcm))
}

unsafe extern "C-unwind" fn receive_audio(
    _: AudioObjectID,
    _: NonNull<AudioTimeStamp>,
    input: NonNull<AudioBufferList>,
    _: NonNull<AudioTimeStamp>,
    _: NonNull<AudioBufferList>,
    _: NonNull<AudioTimeStamp>,
    context: *mut c_void,
) -> i32 {
    std::panic::catch_unwind(|| {
        let callback = unsafe { &*context.cast::<TapCallback>() };
        if let Some((sample_rate, pcm)) = Pcm::unpack(callback.format.load(Ordering::Relaxed))
            && let Some(sender) = callback.sender.upgrade()
        {
            sender.send(sample_rate, |buf| unsafe {
                let count = (*input.as_ptr()).mNumberBuffers as usize;
                let first = std::ptr::addr_of!((*input.as_ptr()).mBuffers).cast::<AudioBuffer>();
                let buffers = std::slice::from_raw_parts(first, count);
                pcm.downmix_into(buffers, buf);
            });
        }
        0
    })
    .unwrap_or(-1)
}

#[cfg(test)]
unsafe fn mono_audio<T: Copy>(buffers: &[AudioBuffer], convert: impl Fn(T) -> f32) -> Vec<f32> {
    let mut mono = Vec::new();
    unsafe { mono_audio_into(buffers, &mut mono, convert) };
    mono
}

unsafe fn mono_audio_into<T: Copy>(
    buffers: &[AudioBuffer],
    mono: &mut Vec<f32>,
    convert: impl Fn(T) -> f32,
) {
    mono.clear();
    let mut channels = 0;
    for buffer in buffers {
        let width = buffer.mNumberChannels as usize;
        let data = buffer.mData.cast::<T>();
        let len = buffer.mDataByteSize as usize / size_of::<T>();
        if width == 0 || len == 0 || data.is_null() || !data.is_aligned() {
            continue;
        }
        let samples = unsafe { std::slice::from_raw_parts(data, len) };
        let frames = samples.len() / width;
        if channels == 0 && width == 1 {
            mono.extend(samples.iter().copied().map(&convert));
            channels = 1;
            continue;
        }
        if channels == 0 {
            mono.resize(frames, 0.0);
        } else {
            mono.truncate(frames);
        }
        for (sum, frame) in mono.iter_mut().zip(samples.chunks_exact(width)) {
            *sum += frame.iter().copied().map(&convert).sum::<f32>();
        }
        channels += width;
    }
    if channels > 1 {
        for sample in mono.iter_mut() {
            *sample /= channels as f32;
        }
    }
}

fn check(status: i32, operation: &str) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(audio_error(status, operation))
    }
}

fn audio_error(status: i32, operation: &str) -> anyhow::Error {
    if [kAudioHardwareNotRunningError, kAudioDevicePermissionsError].contains(&status) {
        anyhow!(SYSTEM_PERMISSION_DENIED)
    } else {
        anyhow!("Could not {operation} (Core Audio status {status}).")
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::recorder::Problem;

    #[test]
    fn the_atomic_capture_format_round_trips_rate_and_sample_type() {
        let active = AtomicU64::new(0);
        assert_eq!(Pcm::unpack(active.load(Ordering::Relaxed)), None);
        for (rate, pcm) in [
            (48_000, Pcm::Float32),
            (16_000, Pcm::Signed16),
            (48_000, Pcm::Signed32),
            (u32::MAX, Pcm::Float32),
        ] {
            active.store(pcm.pack(rate), Ordering::Relaxed);
            assert_eq!(
                Pcm::unpack(active.load(Ordering::Relaxed)),
                Some((rate, pcm))
            );
        }
        assert_eq!(Pcm::unpack(u64::MAX), None);
    }

    #[test]
    fn a_queued_notification_after_listener_removal_ignores_the_retired_context() {
        let address = property_address(kAudioTapPropertyFormat);
        let result = unsafe { format_changed(0, 1, NonNull::from(&address), listener_context(0)) };
        assert_eq!(result, 0);
    }

    #[test]
    fn tap_description_is_private_unmuted_and_excludes_its_own_process() {
        let description = unsafe { CATapDescription::new() };
        configure(&description, Some(42), None);
        unsafe {
            assert!(description.isPrivate());
            assert!(description.isExclusive());
            assert!(description.isMono());
            assert!(description.isMixdown());
            assert_eq!(description.isMuted(), CATapMuteBehavior::Unmuted);
            assert_eq!(
                description.processes().to_vec(),
                [NSNumber::numberWithUnsignedInt(42)]
            );
            assert!(description.deviceUID().is_none());
        }
        let description = unsafe { CATapDescription::new() };
        configure(&description, None, Some("headset-uid"));
        unsafe {
            assert_eq!(description.deviceUID().unwrap().to_string(), "headset-uid");
            assert_eq!(description.stream().unwrap().intValue(), 0);
            assert!(description.processes().is_empty());
        }
    }

    #[test]
    fn core_audio_permission_errors_map_to_the_system_settings_prompt() {
        for status in [kAudioHardwareNotRunningError, kAudioDevicePermissionsError] {
            assert_eq!(
                Problem::from_message(&audio_error(status, "start").to_string()),
                Problem::SystemBlocked,
            );
        }
        assert_eq!(
            audio_error(-50, "start").to_string(),
            "Could not start (Core Audio status -50)."
        );
    }

    thread_local! {
        static DESTROYED: RefCell<Vec<AudioObjectID>> = const { RefCell::new(Vec::new()) };
    }

    unsafe extern "C-unwind" fn record_destroy(id: AudioObjectID) -> i32 {
        DESTROYED.with_borrow_mut(|ids| ids.push(id));
        0
    }

    #[test]
    fn aggregate_is_released_before_its_tap_and_a_partial_start_releases_the_tap() {
        let object = |id| AudioObject {
            id,
            destroy: record_destroy,
        };
        drop(Tap {
            aggregate: object(1),
            source: object(2),
            sample_rate: 48_000,
            pcm: Pcm::Float32,
        });
        let failed_start = || -> Result<()> {
            let _tap = object(3);
            check(-50, "create private aggregate input")
        };
        assert!(failed_start().is_err());
        DESTROYED.with_borrow(|ids| assert_eq!(*ids, [1, 2, 3]));
    }

    fn buffer<T>(data: &mut [T], width: u32) -> AudioBuffer {
        AudioBuffer {
            mNumberChannels: width,
            mDataByteSize: size_of_val(data) as u32,
            mData: data.as_mut_ptr().cast(),
        }
    }

    #[test]
    fn packed_integer_tap_formats_convert_to_normalized_mono_samples() {
        let mut format = AudioStreamBasicDescription {
            mSampleRate: 48_000.0,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsPacked | kAudioFormatFlagIsSignedInteger,
            mBytesPerPacket: 4,
            mFramesPerPacket: 1,
            mBytesPerFrame: 4,
            mChannelsPerFrame: 2,
            mBitsPerChannel: 16,
            mReserved: 0,
        };
        let (rate, pcm) = capture_format(&format).unwrap();
        assert_eq!(rate, 48_000);
        let mut samples = [i16::MIN, 0, 16_384, 0];
        assert_eq!(
            unsafe { pcm.downmix(&[buffer(&mut samples, 2)]) },
            [-0.5, 0.25]
        );

        format.mBitsPerChannel = 32;
        format.mBytesPerFrame = 8;
        format.mBytesPerPacket = 8;
        let (_, pcm) = capture_format(&format).unwrap();
        let mut samples = [i32::MIN, 0, 1 << 30, 0];
        assert_eq!(
            unsafe { pcm.downmix(&[buffer(&mut samples, 2)]) },
            [-0.5, 0.25]
        );

        format.mFormatFlags |= kAudioFormatFlagIsBigEndian;
        assert!(capture_format(&format).is_err());
    }

    #[test]
    fn unmute_elements_clears_settable_muted_channels_without_duplicate_restores() {
        let state = RefCell::new(BTreeMap::from([
            (kAudioObjectPropertyElementMain, 1u32),
            (1u32, 1u32),
        ]));
        let mut restores = Vec::new();
        unmute_elements(
            &mut restores,
            |element| state.borrow().get(&element).copied(),
            |element| element == kAudioObjectPropertyElementMain,
            |element, value| {
                state.borrow_mut().insert(element, value);
                true
            },
        );
        assert_eq!(restores, [(kAudioObjectPropertyElementMain, 1)]);
        assert_eq!(state.borrow()[&kAudioObjectPropertyElementMain], 0);
        assert_eq!(state.borrow()[&1], 1);

        state
            .borrow_mut()
            .insert(kAudioObjectPropertyElementMain, 1);
        unmute_elements(
            &mut restores,
            |element| state.borrow().get(&element).copied(),
            |element| element == kAudioObjectPropertyElementMain,
            |element, value| {
                state.borrow_mut().insert(element, value);
                true
            },
        );
        assert_eq!(restores, [(kAudioObjectPropertyElementMain, 1)]);
        assert_eq!(state.borrow()[&kAudioObjectPropertyElementMain], 0);
    }

    #[test]
    fn interleaved_and_planar_tap_buffers_produce_the_same_mono_audio() {
        let mut stereo = [0.0f32, 1.0, -0.5, 0.0];
        let mut left = [0.0f32, -0.5];
        let mut right = [1.0f32, 0.0];
        let interleaved = buffer(&mut stereo, 2);
        let left = buffer(&mut left, 1);
        let right = buffer(&mut right, 1);
        unsafe {
            assert_eq!(
                mono_audio(&[interleaved], |sample: f32| sample),
                [0.5, -0.25]
            );
            assert_eq!(
                mono_audio(&[left, right], |sample: f32| sample),
                [0.5, -0.25]
            );
        }
    }

    #[test]
    fn refresh_format_keeps_previous_valid_format_on_read_error() {
        let initial = Pcm::Float32.pack(48_000);
        let callback = TapCallback {
            sender: Weak::new(),
            format: AtomicU64::new(initial),
            tap_id: Mutex::new(Some(7)),
        };
        assert!(
            callback
                .refresh_format_with(|_| anyhow::bail!("transient failure"))
                .is_err()
        );
        assert_eq!(
            Pcm::unpack(callback.format.load(Ordering::Relaxed)),
            Some((48_000, Pcm::Float32))
        );
        callback
            .refresh_format_with(|_| Ok((44_100, Pcm::Signed16)))
            .unwrap();
        assert_eq!(
            Pcm::unpack(callback.format.load(Ordering::Relaxed)),
            Some((44_100, Pcm::Signed16))
        );
    }

    #[test]
    fn explicit_device_uid_does_not_fall_back_to_default_input() {
        assert_eq!(
            resolve_input_device_id(
                Some("missing-uid"),
                |_| None,
                || panic!("unexpected fallback")
            ),
            None
        );
        assert_eq!(
            resolve_input_device_id(
                Some("zero-uid"),
                |_| Some(0),
                || panic!("unexpected fallback")
            ),
            None
        );
        assert_eq!(
            resolve_input_device_id(
                Some("known-uid"),
                |_| Some(42),
                || panic!("unexpected fallback")
            ),
            Some(42)
        );
        assert_eq!(
            resolve_input_device_id(None, |_| panic!("unexpected uid lookup"), || Some(99)),
            Some(99)
        );
    }
}
