//! Feed HID multi-axis controller motion to the focused 3D viewport. The reader scans
//! and reads devices off the UI thread. SolidCraft parses the device's report layout.

use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use std::time::{Duration, Instant};

use coppercraft_3d::{Camera, Vec3};
use hidapi::{HidApi, HidDevice};
use solidcraft_ui_kit::space_mouse::{Descriptor, FULL_SCALE, Layout};

const STALE: Duration = Duration::from_millis(150);

type Reading = [Option<(i16, Instant)>; 6];

#[derive(Default)]
struct Reader {
    active: AtomicBool,
    reading: Mutex<Reading>,
    #[cfg(target_os = "macos")]
    driver_connected: AtomicBool,
}

#[derive(Default)]
pub(super) struct Input {
    active: bool,
    reader: Option<Arc<Reader>>,
    last_motion: Option<Instant>,
}

impl Input {
    pub(super) fn activate(&mut self, active: bool) {
        if self.active && !active {
            self.last_motion = None;
            if let Some(reader) = &self.reader {
                reader.active.store(false, Ordering::Relaxed);
                if let Ok(mut reading) = reader.reading.lock() {
                    *reading = [None; 6];
                }
            }
        }
        self.active = active;
    }

    pub(super) fn motion(&mut self, ctx: &egui::Context) -> Option<([f64; 6], f64)> {
        if !self.active || !ctx.input(|i| i.focused) {
            self.last_motion = None;
            return None;
        }
        if self.reader.is_none() {
            let reader = Arc::new(Reader::default());
            let device_reader = Arc::clone(&reader);
            #[cfg(target_os = "macos")]
            start_driver(ctx, &reader);
            let ctx = ctx.clone();
            std::thread::Builder::new().name("coppercraft-space-mouse".into())
                .spawn(move || read_devices(&device_reader, &ctx)).ok()?;
            self.reader = Some(reader);
        }
        let reader = self.reader.as_ref()?;
        reader.active.store(true, Ordering::Relaxed);
        let now = Instant::now();
        let axes = current(&*reader.reading.lock().ok()?, now);
        if axes == [0.0; 6] {
            self.last_motion = None;
            return None;
        }
        let seconds = self.last_motion.replace(now).map_or(1.0 / 60.0, |last| {
            now.duration_since(last).as_secs_f64().min(0.05)
        });
        ctx.request_repaint_after(Duration::from_millis(16));
        Some((axes, seconds))
    }
}

fn current(reading: &Reading, now: Instant) -> [f64; 6] {
    reading.map(|value| {
        let Some((axis, _)) = value.filter(|(_, at)| now.saturating_duration_since(*at) < STALE) else { return 0.0 };
        let normalized = (f64::from(axis) / f64::from(FULL_SCALE)).clamp(-1.0, 1.0);
        normalized.signum() * ((normalized.abs() - 0.07) / 0.93).max(0.0)
    })
}

pub(super) fn navigate(camera: &mut Camera, [x, y, z, rx, ry, rz]: [f64; 6], seconds: f64, height: f64) {
    camera.pan(x * height * seconds * 0.65, z * height * seconds * 0.65, height);
    camera.zoom_at((-y * seconds * 1.6).exp(), None);
    camera.rotate_in_view(Vec3::new(-rx, rz, -ry) * (2.4 * seconds));
}

fn read_devices(reader: &Reader, ctx: &egui::Context) {
    let mut api = None;
    let mut devices = Vec::new();
    let mut last_scan = None;
    let mut active_device = None;
    loop {
        if !reader.active.load(Ordering::Relaxed) || !ctx.input(|i| i.focused) {
            devices.clear();
            last_scan = None;
            active_device = None;
            if let Ok(mut reading) = reader.reading.lock() {
                *reading = [None; 6];
            }
            std::thread::sleep(Duration::from_millis(150));
            continue;
        }
        #[cfg(target_os = "macos")]
        if reader.driver_connected.load(Ordering::Relaxed) {
            devices.clear();
            last_scan = None;
            active_device = None;
            std::thread::sleep(Duration::from_millis(150));
            continue;
        }
        if last_scan.is_none_or(|at: Instant| at.elapsed() >= Duration::from_secs(2)) {
            last_scan = Some(Instant::now());
            if api.is_none() {
                api = HidApi::new().ok();
            }
            if let Some(api) = &mut api
                && api.refresh_devices().is_ok()
            {
                for info in api.device_list().filter(|info| info.usage_page() == 1 && info.usage() == 8) {
                    if devices.iter().any(|(path, _, _): &(std::ffi::CString, HidDevice, Layout)| path.as_c_str() == info.path()) {
                        continue;
                    }
                    if let Ok(device) = info.open_device(api)
                        && let Some(layout) = layout(&device, info.vendor_id())
                    {
                        devices.push((info.path().to_owned(), device, layout));
                    }
                }
            }
        }
        if devices.is_empty() {
            std::thread::sleep(Duration::from_millis(150));
            continue;
        }
        let timeout = if devices.len() == 1 { 50 } else { 5 };
        let mut bytes = [0u8; 256];
        devices.retain(|(path, device, layout)| match device.read_timeout(&mut bytes, timeout) {
            Ok(0) => true,
            Ok(len) => {
                if let Some(report) = layout.decode(&bytes[..len]) {
                    let moved = report.axes.iter().flatten().any(|axis| axis.unsigned_abs() > 24);
                    let mut repaint = false;
                    if let Ok(mut axes) = reader.reading.lock() {
                        if moved && active_device.as_ref() != Some(path) {
                            active_device = Some(path.clone());
                            *axes = [None; 6];
                        }
                        if active_device.as_ref() == Some(path) {
                            let now = Instant::now();
                            for (old, new) in axes.iter_mut().zip(report.axes) {
                                if let Some(axis) = new {
                                    repaint |= old.map_or(0, |(value, _)| value) != axis || moved;
                                    *old = Some((axis, now));
                                }
                            }
                        }
                    }
                    if repaint {
                        ctx.request_repaint();
                    }
                }
                true
            }
            Err(_) => {
                if active_device.as_ref() == Some(path) {
                    active_device = None;
                    if let Ok(mut axes) = reader.reading.lock() {
                        *axes = [None; 6];
                    }
                    ctx.request_repaint();
                }
                false
            }
        });
    }
}

#[cfg(target_os = "macos")]
fn start_driver(ctx: &egui::Context, reader: &Arc<Reader>) {
    use solidcraft_3dx_client::Event;

    let (ctx, reader) = (ctx.clone(), Arc::clone(reader));
    let _ = solidcraft_3dx_client::start("CopperCraft", move |event| {
        match event {
            Event::DeviceAdded => reader.driver_connected.store(true, Ordering::Relaxed),
            Event::DeviceRemoved => {
                reader.driver_connected.store(false, Ordering::Relaxed);
                if let Ok(mut reading) = reader.reading.lock() {
                    *reading = [None; 6];
                }
                ctx.request_repaint();
            }
            Event::Axes { translation, rotation } => {
                reader.driver_connected.store(true, Ordering::Relaxed);
                if !reader.active.load(Ordering::Relaxed) || !ctx.input(|i| i.focused) {
                    return;
                }
                let now = Instant::now();
                let [x, y, z] = translation;
                let [rx, ry, rz] = rotation;
                if let Ok(mut reading) = reader.reading.lock() {
                    *reading = [x, y, z, rx, ry, rz].map(|axis| Some((axis, now)));
                }
                ctx.request_repaint();
            }
            Event::Buttons(_) => {}
        }
    }, |_| {});
}

fn layout(device: &HidDevice, vendor: u16) -> Option<Layout> {
    let mut bytes = [0u8; 4096];
    device.get_report_descriptor(&mut bytes).ok()
        .and_then(|len| Descriptor::parse(&bytes[..len]).layout())
        .or_else(|| matches!(vendor, 0x256f | 0x046d).then(Layout::default))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_uses_all_six_axes_and_expires_independently() {
        let now = Instant::now();
        let axes = current(&[
            Some((FULL_SCALE, now)), Some((FULL_SCALE, now)), Some((FULL_SCALE, now)),
            Some((FULL_SCALE, now)), Some((FULL_SCALE, now)), Some((FULL_SCALE, now)),
        ], now);
        assert!(axes.into_iter().all(|axis| (axis - 1.0).abs() < 1e-12));

        let mut camera = Camera::default();
        let before = (camera.target, camera.distance, camera.basis());
        navigate(&mut camera, axes, 0.03, 600.0);
        assert_ne!(camera.target, before.0);
        assert_ne!(camera.distance, before.1);
        assert_ne!(camera.basis(), before.2);
        assert_eq!(current(&[Some((FULL_SCALE, now - STALE)); 6], now), [0.0; 6]);
        for stale in 0..6 {
            let mut reading = [Some((FULL_SCALE, now)); 6];
            reading[stale] = Some((FULL_SCALE, now - STALE));
            let axes = current(&reading, now);
            assert_eq!(axes[stale], 0.0, "axis {stale} is stale");
            assert!(axes.iter().enumerate().all(|(i, axis)| i == stale || (axis - 1.0).abs() < 1e-12), "axis {stale}: the others stay live");
        }
    }
}
