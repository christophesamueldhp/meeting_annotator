use std::ffi::{CStr, c_void};
use std::mem::MaybeUninit;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex, mpsc::Sender};

use anyhow::{Result, anyhow, ensure};
use objc2_core_audio::{
    AudioDeviceCreateIOProcID, AudioDeviceDestroyIOProcID, AudioDeviceIOProcID, AudioDeviceStart,
    AudioDeviceStop, AudioHardwareCreateAggregateDevice, AudioHardwareCreateProcessTap,
    AudioHardwareDestroyAggregateDevice, AudioHardwareDestroyProcessTap,
    AudioObjectGetPropertyData, AudioObjectID, AudioObjectPropertyAddress, CATapDescription,
    CATapMuteBehavior, kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceNameKey,
    kAudioAggregateDeviceTapAutoStartKey, kAudioAggregateDeviceTapListKey,
    kAudioAggregateDeviceUIDKey, kAudioDevicePermissionsError, kAudioHardwareNotRunningError,
    kAudioHardwarePropertyTranslatePIDToProcessObject, kAudioObjectPropertyElementMain,
    kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject, kAudioSubTapDriftCompensationKey,
    kAudioSubTapUIDKey, kAudioTapPropertyFormat,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp,
    kAudioFormatFlagIsBigEndian, kAudioFormatFlagsNativeFloatPacked, kAudioFormatLinearPCM,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSNumber, NSObject, NSOperatingSystemVersion, NSProcessInfo, NSString,
    NSUUID,
};

use crate::recorder::{Msg, SYSTEM_PERMISSION_DENIED};

const NAME: &str = "Meeting Annotator";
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
    _tap: AudioObject,
    pub(crate) sample_rate: u32,
}

pub(crate) struct TapStream {
    tap: Tap,
    io_proc: AudioDeviceIOProcID,
    sender: Arc<Mutex<Option<Sender<Msg>>>>,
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
        configure(&description, current_audio_process(), device_uid);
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
        let format: AudioStreamBasicDescription =
            unsafe { property(tap.id, kAudioTapPropertyFormat, None::<&i32>) }
                .map_err(|status| audio_error(status, "read tap format"))?;
        let sample_rate = sample_rate(&format)?;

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
            _tap: tap,
            sample_rate,
        })
    }

    pub(crate) fn start(self, sender: Sender<Msg>) -> Result<TapStream> {
        let sender = Arc::new(Mutex::new(Some(sender)));
        let mut io_proc = None;
        check(
            unsafe {
                AudioDeviceCreateIOProcID(
                    self.aggregate.id,
                    Some(receive_audio),
                    Arc::as_ptr(&sender).cast_mut().cast(),
                    NonNull::from(&mut io_proc),
                )
            },
            "register system audio callback",
        )?;
        let stream = TapStream {
            tap: self,
            io_proc,
            sender,
        };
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
        unsafe {
            AudioDeviceStop(device, self.io_proc);
            if AudioDeviceDestroyIOProcID(device, self.io_proc) != 0 {
                // Core Audio may still hold the callback pointer if unregistering fails.
                crate::lock(&self.sender).take();
                std::mem::forget(self.sender.clone());
                crate::log::warn("could not unregister the Core Audio capture callback");
            }
        }
    }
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
    let pid = std::process::id() as i32;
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
    let address = AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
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

fn sample_rate(format: &AudioStreamBasicDescription) -> Result<u32> {
    let float_flags = kAudioFormatFlagsNativeFloatPacked | kAudioFormatFlagIsBigEndian;
    ensure!(
        format.mFormatID == kAudioFormatLinearPCM
            && format.mFormatFlags & float_flags == kAudioFormatFlagsNativeFloatPacked
            && format.mBitsPerChannel == 32
            && format.mChannelsPerFrame != 0
            && (1.0..=f64::from(u32::MAX)).contains(&format.mSampleRate),
        "Unsupported Core Audio system capture format."
    );
    Ok(format.mSampleRate.round() as u32)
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
    let samples = unsafe {
        let count = (*input.as_ptr()).mNumberBuffers as usize;
        let first = std::ptr::addr_of!((*input.as_ptr()).mBuffers).cast::<AudioBuffer>();
        mono_audio(std::slice::from_raw_parts(first, count))
    };
    if !samples.is_empty() {
        let sender = unsafe { &*context.cast::<Mutex<Option<Sender<Msg>>>>() };
        if let Ok(sender) = sender.try_lock()
            && let Some(sender) = sender.as_ref()
        {
            let _ = sender.send(Msg::Audio(samples));
        }
    }
    0
}

unsafe fn mono_audio(buffers: &[AudioBuffer]) -> Vec<f32> {
    let mut mono = Vec::new();
    let mut channels = 0;
    for buffer in buffers {
        let width = buffer.mNumberChannels as usize;
        let data = buffer.mData.cast::<f32>();
        let len = buffer.mDataByteSize as usize / size_of::<f32>();
        if width == 0 || len == 0 || data.is_null() || !data.is_aligned() {
            continue;
        }
        let samples = unsafe { std::slice::from_raw_parts(data, len) };
        let frames = samples.len() / width;
        if channels == 0 {
            mono.resize(frames, 0.0);
        } else {
            mono.truncate(frames);
        }
        for (sum, frame) in mono.iter_mut().zip(samples.chunks_exact(width)) {
            *sum += frame.iter().sum::<f32>();
        }
        channels += width;
    }
    if channels > 1 {
        for sample in &mut mono {
            *sample /= channels as f32;
        }
    }
    mono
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
            _tap: object(2),
            sample_rate: 48_000,
        });
        let failed_start = || -> Result<()> {
            let _tap = object(3);
            check(-50, "create private aggregate input")
        };
        assert!(failed_start().is_err());
        DESTROYED.with_borrow(|ids| assert_eq!(*ids, [1, 2, 3]));
    }

    #[test]
    fn interleaved_and_planar_tap_buffers_produce_the_same_mono_audio() {
        fn buffer(data: &mut [f32], width: u32) -> AudioBuffer {
            AudioBuffer {
                mNumberChannels: width,
                mDataByteSize: size_of_val(data) as u32,
                mData: data.as_mut_ptr().cast(),
            }
        }
        let mut stereo = [0.0, 1.0, -0.5, 0.0];
        let mut left = [0.0, -0.5];
        let mut right = [1.0, 0.0];
        let interleaved = buffer(&mut stereo, 2);
        let left = buffer(&mut left, 1);
        let right = buffer(&mut right, 1);
        unsafe {
            assert_eq!(mono_audio(&[interleaved]), [0.5, -0.25]);
            assert_eq!(mono_audio(&[left, right]), [0.5, -0.25]);
        }
    }
}
