//! Which Bluetooth headset the user is listening through.
//!
//! Linux has to switch the headset into a profile with a microphone (see
//! `pulse`). Windows and macOS list the microphone all the time and switch by
//! themselves when it is opened, so they only need to find it.

/// A headset microphone. `id` is what `AudioRecorder::start_with_name` takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Headset {
    pub id: String,
    pub name: String,
}

/// One Bluetooth audio device as Windows or macOS reports it.
#[cfg(any(windows, target_os = "macos", test))]
#[derive(Debug, Clone)]
struct Endpoint {
    /// The device name, as cpal reports it.
    name: String,
    /// Shared by the microphone and speakers of one headset.
    group: String,
    input: bool,
    default_output: bool,
}

/// The microphone belonging to the default output device.
#[cfg(any(windows, target_os = "macos", test))]
fn pick(endpoints: &[Endpoint]) -> Option<Headset> {
    let output = endpoints.iter().find(|e| e.default_output)?;
    endpoints
        .iter()
        .find(|e| e.input && e.group == output.group)
        .map(|mic| Headset {
            id: mic.name.clone(),
            name: mic.name.clone(),
        })
}

/// The Bluetooth headset the user is listening through, if it has a mic.
pub fn headset_in_use() -> Option<Headset> {
    #[cfg(target_os = "linux")]
    {
        use super::pulse;
        pulse::headset_in_use().map(|mic| Headset {
            id: format!("{}{}", pulse::BLUETOOTH_PREFIX, mic.card),
            name: mic.label,
        })
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        pick(&platform::bluetooth_endpoints())
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        None
    }
}

/// Whether the named input device is a Bluetooth one.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn is_bluetooth_mic(name: &str) -> bool {
    platform::bluetooth_endpoints()
        .iter()
        .any(|e| e.input && e.name == name)
}

#[cfg(windows)]
mod platform {
    use super::Endpoint;
    use windows::Win32::Devices::Properties::{
        DEVPKEY_Device_ContainerId, DEVPKEY_Device_EnumeratorName, DEVPKEY_Device_FriendlyName,
        DEVPROPKEY,
    };
    use windows::Win32::Media::Audio::{
        eCapture, eConsole, eRender, EDataFlow, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
        DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
        STGM_READ,
    };
    use windows::Win32::System::Variant::{VT_CLSID, VT_LPWSTR};

    pub(super) fn bluetooth_endpoints() -> Vec<Endpoint> {
        // A thread of its own, so that COM can be set up without clashing with
        // whatever the caller's thread already uses.
        std::thread::spawn(|| unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                return Vec::new();
            }
            let endpoints = read().unwrap_or_else(|error| {
                log::warn!("could not read audio devices: {error}");
                Vec::new()
            });
            CoUninitialize();
            endpoints
        })
        .join()
        .unwrap_or_default()
    }

    unsafe fn read() -> windows::core::Result<Vec<Endpoint>> {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        // No default output just means there is nothing to match against.
        let default_group = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .ok()
            .and_then(|device| describe(&device, eRender))
            .map(|e| e.group);
        let mut endpoints = Vec::new();
        for flow in [eRender, eCapture] {
            let devices = enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
            for index in 0..devices.GetCount()? {
                if let Some(mut endpoint) = describe(&devices.Item(index)?, flow) {
                    endpoint.default_output =
                        flow == eRender && Some(&endpoint.group) == default_group.as_ref();
                    endpoints.push(endpoint);
                }
            }
        }
        Ok(endpoints)
    }

    /// `None` for anything that is not Bluetooth.
    unsafe fn describe(device: &IMMDevice, flow: EDataFlow) -> Option<Endpoint> {
        // Bluetooth drivers enumerate as BTHENUM, BTHHFENUM or BTHLEENUM.
        if !text(device, &DEVPKEY_Device_EnumeratorName)?.starts_with("BTH") {
            return None;
        }
        Some(Endpoint {
            name: text(device, &DEVPKEY_Device_FriendlyName)?,
            group: container(device)?,
            input: flow == eCapture,
            default_output: false,
        })
    }

    unsafe fn text(device: &IMMDevice, key: &DEVPROPKEY) -> Option<String> {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let value = store.GetValue(key as *const _ as *const _).ok()?;
        let raw = &value.as_raw().Anonymous.Anonymous;
        if raw.vt != VT_LPWSTR.0 {
            return None;
        }
        let pointer = *(&raw.Anonymous as *const _ as *const *const u16);
        windows::core::PCWSTR(pointer).to_string().ok()
    }

    /// The id Windows gives every part of one physical device.
    unsafe fn container(device: &IMMDevice) -> Option<String> {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let key = &DEVPKEY_Device_ContainerId as *const DEVPROPKEY;
        let value = store.GetValue(key.cast()).ok()?;
        let raw = &value.as_raw().Anonymous.Anonymous;
        if raw.vt != VT_CLSID.0 {
            return None;
        }
        let pointer = *(&raw.Anonymous as *const _ as *const *const windows::core::GUID);
        pointer.as_ref().map(|guid| format!("{guid:?}"))
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::Endpoint;
    use objc2_core_audio::*;
    use objc2_core_foundation::{CFRetained, CFString};
    use std::ffi::c_void;
    use std::ptr::NonNull;

    const SYSTEM: AudioObjectID = kAudioObjectSystemObject as AudioObjectID;

    pub(super) fn bluetooth_endpoints() -> Vec<Endpoint> {
        let default_output: Option<AudioObjectID> =
            read(SYSTEM, kAudioHardwarePropertyDefaultOutputDevice);
        devices()
            .into_iter()
            .filter(|&device| {
                matches!(
                    read::<u32>(device, kAudioDevicePropertyTransportType),
                    Some(t) if t == kAudioDeviceTransportTypeBluetooth
                        || t == kAudioDeviceTransportTypeBluetoothLE
                )
            })
            .filter_map(|device| {
                let uid = string(device, kAudioDevicePropertyDeviceUID)?;
                Some(Endpoint {
                    name: string(device, kAudioDevicePropertyDeviceNameCFString)?,
                    // A headset's two devices are "<address>:input" and
                    // "<address>:output".
                    group: uid.rsplit_once(':').map_or(uid.clone(), |(a, _)| a.into()),
                    input: size(
                        device,
                        &address(kAudioDevicePropertyStreams, kAudioDevicePropertyScopeInput),
                    ) > 0,
                    default_output: default_output == Some(device),
                })
            })
            .collect()
    }

    fn address(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress {
            mSelector: selector,
            mScope: scope,
            mElement: kAudioObjectPropertyElementMain,
        }
    }

    fn size(object: AudioObjectID, address: &AudioObjectPropertyAddress) -> u32 {
        let mut bytes = 0u32;
        let status = unsafe {
            AudioObjectGetPropertyDataSize(
                object,
                NonNull::from(address),
                0,
                std::ptr::null(),
                NonNull::from(&mut bytes),
            )
        };
        if status == 0 {
            bytes
        } else {
            0
        }
    }

    /// Reads a property into `buffer`, which must be `bytes` long.
    fn fill(
        object: AudioObjectID,
        selector: u32,
        mut bytes: u32,
        buffer: NonNull<c_void>,
    ) -> Option<u32> {
        let address = address(selector, kAudioObjectPropertyScopeGlobal);
        let status = unsafe {
            AudioObjectGetPropertyData(
                object,
                NonNull::from(&address),
                0,
                std::ptr::null(),
                NonNull::from(&mut bytes),
                buffer,
            )
        };
        (status == 0).then_some(bytes)
    }

    /// A fixed-size property of a plain value type.
    fn read<T: Copy + Default>(object: AudioObjectID, selector: u32) -> Option<T> {
        let mut value = T::default();
        let bytes = std::mem::size_of::<T>() as u32;
        fill(object, selector, bytes, NonNull::from(&mut value).cast())?;
        Some(value)
    }

    fn devices() -> Vec<AudioObjectID> {
        let list = address(
            kAudioHardwarePropertyDevices,
            kAudioObjectPropertyScopeGlobal,
        );
        let id_size = std::mem::size_of::<AudioObjectID>();
        let mut ids = vec![0 as AudioObjectID; size(SYSTEM, &list) as usize / id_size];
        let Some(buffer) = NonNull::new(ids.as_mut_ptr()) else {
            return Vec::new();
        };
        let bytes = (ids.len() * id_size) as u32;
        let Some(used) = fill(SYSTEM, kAudioHardwarePropertyDevices, bytes, buffer.cast()) else {
            return Vec::new();
        };
        ids.truncate(used as usize / id_size);
        ids
    }

    fn string(object: AudioObjectID, selector: u32) -> Option<String> {
        let mut value: *const CFString = std::ptr::null();
        let bytes = std::mem::size_of::<*const CFString>() as u32;
        fill(object, selector, bytes, NonNull::from(&mut value).cast())?;
        // The caller owns the returned string.
        let value = unsafe { CFRetained::from_raw(NonNull::new(value.cast_mut())?) };
        Some(value.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(name: &str, group: &str, input: bool, default_output: bool) -> Endpoint {
        Endpoint {
            name: name.into(),
            group: group.into(),
            input,
            default_output,
        }
    }

    #[test]
    fn picks_the_mic_of_the_headset_being_listened_to() {
        let endpoints = [
            endpoint("Other mic", "other", true, false),
            endpoint("Headphones (Buds)", "buds", false, true),
            endpoint("Headset (Buds)", "buds", true, false),
        ];
        assert_eq!(
            pick(&endpoints).map(|h| h.id).as_deref(),
            Some("Headset (Buds)")
        );
    }

    #[test]
    fn picks_nothing_unless_a_headset_with_a_mic_is_the_output() {
        let speaker = [endpoint("Speaker", "speaker", false, true)];
        assert_eq!(pick(&speaker), None);
        let idle = [endpoint("Headset (Buds)", "buds", true, false)];
        assert_eq!(pick(&idle), None);
    }
}
