//! Best-effort MC4000 recovery on a guarded automatic or manual reopen.
//! Probes never receive user PCM. Success depends on the selected output's clock.
use super::{mc4000, DualDeckEngine};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows::{
    core::{Result, GUID, HSTRING},
    Win32::{
        Devices::Properties::{DEVPKEY_Device_ContainerId, DEVPKEY_Device_FriendlyName},
        Media::Audio::*,
        System::Com::{
            StructuredStorage::{PropVariantToGUID, PropVariantToString},
            *,
        },
    },
};

static BUSY: AtomicBool = AtomicBool::new(false);

pub(super) fn try_wake(engine: &DualDeckEngine) -> Option<std::thread::JoinHandle<()>> {
    let key = engine.output_device_key()?;
    let id = key.endpoint_id.clone()?;
    if key.backend != "WASAPI" || !mc4000(&key.name) || BUSY.swap(true, Ordering::AcqRel) {
        return None;
    }
    // A hung driver call must never queue more probe threads on a retry.
    struct Permit;
    impl Drop for Permit {
        fn drop(&mut self) {
            BUSY.store(false, Ordering::Release);
        }
    }
    let permit = Permit;
    std::thread::Builder::new()
        .name("mc4000-silent-probe".into())
        .spawn(move || {
            let _permit = permit;
            let _ = probe(&id);
        })
        .ok()
}

fn same_unit(target: GUID, other: GUID) -> bool {
    // Reject missing identity and the generic Windows system container.
    target != GUID::zeroed()
        && target != GUID::from_u128(0x00000000_0000_0000_ffff_ffffffffffff)
        && other == target
}

fn probe(id: &str) -> Result<usize> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: balances the successful call on this private worker.
            unsafe { CoUninitialize() }
        }
    }
    // SAFETY: COM interfaces stay on this thread, and drop before Apartment.
    // The device comes from the exact selected endpoint ID, never a default.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _apartment = Apartment;
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let target = devices.GetDevice(&HSTRING::from(id))?;
        let (name, container) = identity(&target)?;
        if !mc4000(&name) || !same_unit(container, container) {
            return Ok(0);
        }
        let outputs = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let mut lines = [None, None];
        for i in 0..outputs.GetCount()? {
            let device = outputs.Item(i)?;
            let Ok((label, other)) = identity(&device) else {
                continue;
            };
            if !same_unit(container, other) || label == name {
                continue;
            }
            let slot = match label.to_ascii_lowercase().as_str() {
                "line 1/2 (denon dj mc4000)" => 0,
                "line 3/4 (denon dj mc4000)" => 1,
                _ => continue,
            };
            if lines[slot].replace(device).is_some() {
                return Ok(0);
            }
        }
        Ok(lines
            .into_iter()
            .flatten()
            .filter(|line| silent_buffer(line).is_ok())
            .count())
    }
}

fn identity(device: &IMMDevice) -> Result<(String, GUID)> {
    // SAFETY: read-only endpoint property store. The DEVPROPKEY constants
    // have the PROPERTYKEY layout used by IPropertyStore, as in audio_identity.
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ)?;
        let value = store.GetValue(&DEVPKEY_Device_ContainerId as *const _ as *const _)?;
        let container = PropVariantToGUID(&value)?;
        let name = store.GetValue(&DEVPKEY_Device_FriendlyName as *const _ as *const _)?;
        let mut buf = [0u16; 513];
        PropVariantToString(&name, &mut buf)?;
        let end = buf.iter().position(|v| *v == 0).unwrap_or_default();
        Ok((String::from_utf16_lossy(&buf[..end]), container))
    }
}

fn silent_buffer(device: &IMMDevice) -> Result<()> {
    // SAFETY: WASAPI owns the packet. ReleaseBuffer(SILENT) explicitly
    // renders zeros without reading buffer memory. Free the COM mix format
    // even on failed initialization. No exclusive mode or route changes.
    unsafe {
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 1_000_000, 0, format, None);
        CoTaskMemFree(Some(format.cast()));
        init?;
        let render: IAudioRenderClient = client.GetService()?;
        let frames = client.GetBufferSize()?;
        if frames > 0 {
            render.GetBuffer(frames)?;
            render.ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
            client.Start()?;
            std::thread::sleep(Duration::from_millis(100));
            client.Stop()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_other_units_unbound_endpoints_and_non_denon_outputs() {
        let a = GUID::from_u128(42);
        assert!(same_unit(a, a));
        assert!(!same_unit(a, GUID::from_u128(43)));
        assert!(!same_unit(GUID::zeroed(), GUID::zeroed()));
        let root = GUID::from_u128(0x00000000_0000_0000_ffff_ffffffffffff);
        assert!(!same_unit(root, root));
        assert!(mc4000("Lautsprecher (Denon DJ MC4000)"));
        assert!(!mc4000("Speakers (Realtek Audio)"));
    }

    #[test]
    #[ignore = "injects a stream fault into an isolated silent MC4000 controller"]
    fn attached_denon_automatic_reopen_after_injected_fault() {
        use crate::{controller::AudioController, playback::DeckId};
        use std::{rc::Rc, sync::Arc, time::Instant};

        i_slint_backend_testing::init_no_event_loop();
        let ui = crate::desktop_window().unwrap();
        let name = "Lautsprecher (Denon DJ MC4000)";
        let id =
            crate::audio_identity::unique_id(&crate::audio_identity::endpoints().unwrap(), name)
                .unwrap();
        let device = crate::audio_devices::DeviceSelector {
            backend: "WASAPI".into(),
            name: name.into(),
            endpoint_id: Some(id.clone()),
        };
        let old = Rc::new(DualDeckEngine::open_selected(Some(&device)).unwrap());
        assert_eq!(
            old.output_device_key().unwrap().endpoint_id.as_ref(),
            Some(&id)
        );
        let c = AudioController::wire(&ui, old.clone(), Arc::new(|| None), Arc::new(|| None));
        let start = Instant::now();
        old.inject_output_failure();
        while Rc::ptr_eq(&old, &c.engine.borrow()) {
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "{}",
                ui.get_audio_device_status()
            );
            c.handle_output_failure();
            c.poll_device_switch();
            std::thread::sleep(Duration::from_millis(25));
        }
        let new = c.engine.borrow();
        assert!(old
            .output_device_key()
            .unwrap()
            .same_device(new.output_device_key().unwrap()));
        assert!(!new.output_failed() && ui.get_audio_startup_warning().is_empty());
        assert!(!new.snapshot(DeckId::A).playing && !new.snapshot(DeckId::B).playing);
        assert_eq!(ui.get_view_mode(), crate::LayoutMode::Fluid);
        println!(
            "Automatic MC4000 recovery after injected fault in {:?}, {} frames at {} Hz",
            start.elapsed(),
            new.rendered_frames(),
            new.output_rate()
        );
    }

    #[test]
    #[ignore = "opens only the attached MC4000 and its two line pairs with digital silence"]
    fn attached_denon_silent_probe_and_verified_reopen() {
        let endpoints = crate::audio_identity::endpoints().unwrap();
        let name = "Lautsprecher (Denon DJ MC4000)";
        let id = crate::audio_identity::unique_id(&endpoints, name).unwrap();
        let device = crate::audio_devices::DeviceSelector {
            backend: "WASAPI".into(),
            name: name.into(),
            endpoint_id: Some(id.clone()),
        };
        let open = || DualDeckEngine::open_selected(Some(&device)).unwrap();
        let old = open();
        assert_eq!(
            old.output_device_key().unwrap().endpoint_id.as_ref(),
            Some(&id)
        );
        old.retire_output();
        let mut new = super::super::Candidate::new(open());
        assert!(old
            .output_device_key()
            .unwrap()
            .same_device(new.engine.output_device_key().unwrap()));
        let attempts = std::thread::spawn(move || probe(&id).unwrap())
            .join()
            .unwrap();
        assert_eq!(attempts, 2);
        while !new.ready(false).unwrap() {
            std::thread::sleep(Duration::from_millis(25));
        }
        println!(
            "Same endpoint, {attempts} silent line probes, {} rendered frames at {} Hz",
            new.engine.rendered_frames(),
            new.engine.output_rate()
        );
    }
}
