//! Battery, power modes and plans, screen brightness.
use crate::Post;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use windows::core::*;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::SystemServices::{GUID_POWERSCHEME_PERSONALITY, NO_SUBGROUP_GUID};
use windows::Win32::System::IO::DeviceIoControl;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    pub plugged: bool,
    pub saver: bool,
    pub minutes: Option<u32>,
}
pub fn battery() -> Option<Battery> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    // 128: no battery; 255: unknown.
    (s.BatteryFlag & 128 == 0 && s.BatteryFlag != 255 && s.BatteryLifePercent <= 100).then_some(Battery {
        percent: s.BatteryLifePercent,
        charging: s.BatteryFlag & 8 != 0,
        plugged: s.ACLineStatus == 1,
        saver: s.SystemStatusFlag == 1,
        minutes: (s.BatteryLifeTime != u32::MAX).then_some(s.BatteryLifeTime / 60),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Efficiency,
    Balanced,
    Performance,
}
const EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const BETTER: GUID = GUID::from_u128(0x3af9b8d9_7c97_431d_ad78_34a8bfea439f);
const BEST: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

fn powrprof(name: PCSTR) -> Option<unsafe extern "system" fn() -> isize> {
    static DLL: OnceLock<Option<isize>> = OnceLock::new();
    let h = (*DLL.get_or_init(|| unsafe { LoadLibraryExW(w!("powrprof.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok().map(|h| h.0 as isize) }))?;
    unsafe { GetProcAddress(HMODULE(h as _), name) }
}
type Read = unsafe extern "system" fn(*mut GUID) -> u32;
type Write = unsafe extern "system" fn(*const GUID) -> u32;
/// What reads and writes the mode, belonging together. Newer versions of Windows remember one for the mains and one for
/// the battery, and what is in effect may be another: reading that would undo every choice in the interface.
fn modes() -> Option<(Read, Write)> {
    let own = match ac_plugged().unwrap_or(true) {
        true => (s!("PowerGetUserConfiguredACPowerMode"), s!("PowerSetUserConfiguredACPowerMode")),
        false => (s!("PowerGetUserConfiguredDCPowerMode"), s!("PowerSetUserConfiguredDCPowerMode")),
    };
    let set = s!("PowerSetActiveOverlayScheme");
    [own, (s!("PowerGetActualOverlayScheme"), set), (s!("PowerGetEffectiveOverlayScheme"), set)].into_iter().find_map(|(get, set)| unsafe {
        Some((std::mem::transmute::<unsafe extern "system" fn() -> isize, Read>(powrprof(get)?), std::mem::transmute::<unsafe extern "system" fn() -> isize, Write>(powrprof(set)?)))
    })
}
/// The slider in Windows' power settings. `None` when the current plan has no modes.
pub fn mode() -> Option<Mode> {
    let mut g = GUID::zeroed();
    (active_plan().is_none_or(|p| has_modes(&p)) && unsafe { modes()?.0(&mut g) } == 0).then_some(match g {
        EFFICIENCY => Mode::Efficiency,
        BEST | BETTER => Mode::Performance,
        _ => Mode::Balanced,
    })
}
fn set_mode(m: Mode) {
    let g = match m {
        Mode::Efficiency => EFFICIENCY,
        Mode::Balanced => GUID::zeroed(),
        Mode::Performance => BEST,
    };
    if let Some((_, write)) = modes() {
        unsafe { write(&g) };
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub id: u128,
    pub name: String,
    pub active: bool,
}
fn active_plan() -> Option<GUID> {
    unsafe {
        let mut p = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut p).is_err() || p.is_null() {
            return None;
        }
        let g = *p;
        let _ = LocalFree(Some(HLOCAL(p as _)));
        Some(g)
    }
}
/// Every plan is of one of three kinds, also those of its maker: saving, fast or balanced. Only the last has modes, but
/// asked for the mode of another one Windows says "balanced".
fn has_modes(plan: &GUID) -> bool {
    let mut kind = 2;
    let _ = unsafe { PowerReadACValueIndex(None, Some(plan), Some(&NO_SUBGROUP_GUID), Some(&GUID_POWERSCHEME_PERSONALITY), &mut kind) };
    kind == 2
}
pub fn plans() -> Vec<Plan> {
    unsafe {
        let active = active_plan();
        let mut out = vec![];
        for i in 0.. {
            let (mut g, mut n) = (GUID::zeroed(), 16u32);
            if PowerEnumerate(None, None, None, ACCESS_SCHEME, i, Some(&mut g as *mut _ as _), &mut n).is_err() {
                break;
            }
            let (mut b, mut n) = ([0u16; 256], 512u32);
            if PowerReadFriendlyName(None, Some(&g), None, None, Some(b.as_mut_ptr() as _), &mut n).is_ok() {
                out.push(Plan { id: g.to_u128(), name: crate::util::text(&b), active: Some(g) == active });
            }
        }
        out
    }
}
fn set_plan(id: u128) {
    let _ = unsafe { PowerSetActiveScheme(None, Some(&GUID::from_u128(id))) };
}

#[derive(Clone, Copy, Debug)]
pub enum Pick {
    Refresh,
    Mode(Mode),
    Plan(u128),
}
/// Sets and tells the mode and the plans away from the interface: Windows takes a third of a second to say which mode is on.
pub fn schemes(post: Post<(Option<Mode>, Vec<Plan>)>) -> Sender<Pick> {
    let (tx, rx) = channel::<Pick>();
    crate::util::thread("schemes", move || {
        let mut next = rx.recv().ok();
        while let Some(first) = next {
            for p in std::iter::once(first).chain(rx.try_iter()) {
                match p {
                    Pick::Refresh => {}
                    Pick::Mode(m) => set_mode(m),
                    Pick::Plan(id) => set_plan(id),
                }
            }
            let now = (mode(), plans());
            // What was picked meanwhile makes this answer an old one.
            next = rx.try_recv().ok();
            if next.is_none() {
                post(now);
                next = rx.recv().ok();
            }
        }
    });
    tx
}

/// One screen whose brightness can be changed, 0–1.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub monitor: isize,
    pub level: f32,
}
#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    Refresh,
    Set(isize, f32),
}

const QUERY: u32 = 0x23_0498;
const SET: u32 = 0x23_049C;
fn ac_plugged() -> Option<bool> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    match s.ACLineStatus {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}
fn panel_level(b: [u8; 3], plugged: Option<bool>) -> f32 {
    let raw = match b[0] {
        1 => b[1],
        2 => b[2],
        _ => {
            if plugged == Some(false) {
                b[2]
            } else {
                b[1]
            }
        }
    };
    raw.min(100) as f32 / 100.0
}
/// The laptop's own panel.
fn panel(set: Option<f32>) -> Option<f32> {
    unsafe {
        let h = CreateFileW(w!(r"\\.\LCD"), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, Default::default(), None).ok()?;
        let mut n = 0u32;
        let r = if let Some(v) = set {
            let v = v.clamp(0.0, 1.0);
            let p = (v * 100.0).round() as u8;
            let b = [3u8, p, p];
            DeviceIoControl(h, SET, Some(b.as_ptr() as _), 3, None, 0, Some(&mut n), None).ok().map(|_| v)
        } else {
            let mut b = [0u8; 3];
            DeviceIoControl(h, QUERY, None, 0, Some(b.as_mut_ptr() as _), 3, Some(&mut n), None).ok().filter(|_| n == 3).map(|_| panel_level(b, ac_plugged()))
        };
        let _ = CloseHandle(h);
        r
    }
}
thread_local! {
    /// The darkest and the brightest of the monitors that were asked.
    static RANGES: std::cell::RefCell<std::collections::HashMap<isize, (u32, u32)>> = Default::default();
}
/// A monitor on a cable, through DDC/CI. Each call takes tens of milliseconds.
fn external(id: isize, set: Option<f32>) -> Option<f32> {
    unsafe {
        let m = HMONITOR(id as _);
        let mut n = 0;
        GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut n).ok()?;
        let mut v = vec![PHYSICAL_MONITOR::default(); n as usize];
        GetPhysicalMonitorsFromHMONITOR(m, &mut v).ok()?;
        let mut out = None;
        for p in &v {
            let h = p.hPhysicalMonitor;
            // While a slider is dragged there is no time to ask again. Two monitors that show the same can differ.
            let known = RANGES.with_borrow(|r| r.get(&id).copied()).filter(|_| v.len() == 1);
            if let Some((x, (lo, hi))) = set.zip(known) {
                if SetMonitorBrightness(h, lo + ((hi - lo) as f32 * x).round() as u32) != 0 {
                    out = set;
                    continue;
                }
            }
            let (mut lo, mut now, mut hi) = (0, 0, 0);
            if GetMonitorBrightness(h, &mut lo, &mut now, &mut hi) != 0 && hi > lo {
                out = Some((now.saturating_sub(lo)) as f32 / (hi - lo) as f32);
                RANGES.with_borrow_mut(|r| r.insert(id, (lo, hi)));
                if let Some(x) = set {
                    if SetMonitorBrightness(h, lo + ((hi - lo) as f32 * x).round() as u32) != 0 {
                        out = set;
                    }
                }
            }
        }
        let _ = DestroyPhysicalMonitors(&v);
        out
    }
}

/// Is a screen wired into the computer itself, going by how Windows says it is connected?
fn built_in(t: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> bool {
    [DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED].contains(&t)
}
/// The names (`\\.\DISPLAY1`) of the screens in use that are built in. `None` when Windows does not say.
fn built_in_names() -> Option<Vec<String>> {
    unsafe {
        let (mut np, mut nm) = (0, 0);
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).ok().ok()?;
        let (mut paths, mut modes) = (vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize], vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize]);
        QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None).ok().ok()?;
        paths.truncate(np as usize);
        let mut out = vec![];
        for p in paths.iter().filter(|p| built_in(p.targetInfo.outputTechnology)) {
            let mut n = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            n.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            n.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            n.header.adapterId = p.sourceInfo.adapterId;
            n.header.id = p.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut n.header) == 0 {
                out.push(crate::util::text(&n.viewGdiDeviceName));
            }
        }
        Some(out)
    }
}
/// The monitor that is the laptop's own panel. It need not be the main one: with a big screen on the desk it seldom is.
fn own_panel(all: &[crate::util::Monitor], names: Option<&[String]>) -> Option<isize> {
    let found = match names {
        Some(n) => all.iter().find(|m| n.contains(&m.name)).map(|m| m.id),
        None => all.iter().find(|m| m.primary || all.len() == 1).map(|m| m.id),
    };
    // A MUX laptop in dGPU-only mode can report its internal panel as an external DisplayPort target, leaving no
    // built-in path. With only one screen there is no doubt that it is the panel; on a desktop `\\.\LCD` fails
    // harmlessly and the other paths are tried.
    found.or_else(|| (all.len() == 1).then(|| all[0].id))
}

/// Windows counts the brightness of ordinary content on an HDR screen in thousandths of 80 nits.
/// Its own slider has a hundred steps, from 80 to 480 nits.
const DIMMEST: u32 = 1000;
const STEP: u32 = 50;
fn level_of(white: u32) -> f32 {
    (white.saturating_sub(DIMMEST) as f32 / STEP as f32 / 100.0).min(1.0)
}
fn white_of(level: f32) -> u32 {
    DIMMEST + STEP * (level.clamp(0.0, 1.0) * 100.0).round() as u32
}

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2`, which tells HDR from a wide range of colours.
#[repr(C)]
struct ColorInfo {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
    encoding: u32,
    bits: u32,
    mode: u32,
}
#[repr(C)]
struct SetWhite {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    white: u32,
    last: u8,
}
const COLOR_INFO: i32 = 15;
const HDR: u32 = 2;
/// Not documented, though Twinkle Tray uses it too. So the answer is always checked.
const SET_WHITE: i32 = 0xFFFF_FFEE_u32 as i32;
static REFUSED: AtomicBool = AtomicBool::new(false);

fn header<T>(kind: i32, t: &DISPLAYCONFIG_PATH_TARGET_INFO) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(kind), size: size_of::<T>() as u32, adapterId: t.adapterId, id: t.id }
}
/// Whether a target shows HDR right now. Versions of Windows without the newer question only know "advanced colour".
fn shows_hdr(t: &DISPLAYCONFIG_PATH_TARGET_INFO) -> bool {
    unsafe {
        let mut c = ColorInfo { header: header::<ColorInfo>(COLOR_INFO, t), flags: 0, encoding: 0, bits: 0, mode: 0 };
        if DisplayConfigGetDeviceInfo(&mut c.header) == 0 {
            return c.mode == HDR;
        }
        let kind = DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO.0;
        let mut c = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO { header: header::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(kind, t), ..Default::default() };
        DisplayConfigGetDeviceInfo(&mut c.header) == 0 && c.Anonymous.value & 2 != 0
    }
}
/// Which picture goes to which screen.
fn paths() -> Vec<DISPLAYCONFIG_PATH_INFO> {
    unsafe {
        let (mut n, mut k) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n, &mut k) != ERROR_SUCCESS {
            return vec![];
        }
        let (mut paths, mut modes) = (vec![DISPLAYCONFIG_PATH_INFO::default(); n as usize], vec![DISPLAYCONFIG_MODE_INFO::default(); k as usize]);
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut n, paths.as_mut_ptr(), &mut k, modes.as_mut_ptr(), None) != ERROR_SUCCESS {
            return vec![];
        }
        paths.truncate(n as usize);
        paths
    }
}
/// Do two screens show the same picture, as a laptop and a projector do?
pub fn duplicated() -> bool {
    let paths = paths();
    let source = |p: &DISPLAYCONFIG_PATH_INFO| (p.sourceInfo.adapterId.HighPart, p.sourceInfo.adapterId.LowPart, p.sourceInfo.id);
    paths.iter().enumerate().any(|(i, p)| paths[..i].iter().any(|q| source(q) == source(p)))
}
/// The targets behind a screen on a cable that shows HDR; more than one when it is duplicated.
fn hdr_targets(m: isize) -> Vec<DISPLAYCONFIG_PATH_TARGET_INFO> {
    let Some(screen) = crate::util::monitors().into_iter().find(|s| s.id == m) else { return vec![] };
    let paths = paths();
    unsafe {
        let here = |p: &DISPLAYCONFIG_PATH_INFO| {
            let header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: p.sourceInfo.adapterId,
                id: p.sourceInfo.id,
            };
            let mut s = DISPLAYCONFIG_SOURCE_DEVICE_NAME { header, ..Default::default() };
            DisplayConfigGetDeviceInfo(&mut s.header) == 0 && crate::util::text(&s.viewGdiDeviceName) == screen.name
        };
        // The panel of a laptop keeps its own brightness, with HDR too.
        paths.iter().filter(|p| here(p)).map(|p| p.targetInfo).filter(|t| !built_in(t.outputTechnology) && shows_hdr(t)).collect()
    }
}
/// A screen that shows HDR. Some of them take a brightness over the cable and then do nothing with it, so
/// this is the one Windows has for ordinary content, as in Settings → Display → HDR.
fn hdr(m: isize, set: Option<f32>) -> Option<f32> {
    if REFUSED.load(Ordering::Relaxed) {
        return None;
    }
    let mut out = None;
    for t in hdr_targets(m) {
        unsafe {
            if let Some(v) = set {
                let s = SetWhite { header: header::<SetWhite>(SET_WHITE, &t), white: white_of(v), last: 1 };
                if DisplayConfigSetDeviceInfo(&s.header) != 0 {
                    REFUSED.store(true, Ordering::Relaxed);
                    return None;
                }
                out = set;
            } else {
                let kind = DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL.0;
                let mut w = DISPLAYCONFIG_SDR_WHITE_LEVEL { header: header::<DISPLAYCONFIG_SDR_WHITE_LEVEL>(kind, &t), ..Default::default() };
                if DisplayConfigGetDeviceInfo(&mut w.header) == 0 {
                    out = Some(level_of(w.SDRWhiteLevel));
                }
            }
        }
    }
    out
}

/// The laptop panel is asked as such first; everything else only by way of its own cable, never by way of the panel.
fn level(m: isize, own: Option<isize>, set: Option<f32>) -> Option<f32> {
    (own == Some(m)).then(|| panel(set)).flatten().or_else(|| hdr(m, set)).or_else(|| external(m, set))
}

#[derive(Default)]
struct SlotState {
    pending_set: Option<(Option<isize>, f32)>,
    pending_refresh: Option<(u64, Option<isize>)>,
    closed: bool,
}

#[derive(Default)]
struct RefreshState {
    generation: u64,
    order: Vec<isize>,
    levels: HashMap<isize, Option<f32>>,
}

impl RefreshState {
    fn snapshot(&self) -> Vec<Screen> {
        self.order.iter().filter_map(|m| self.levels.get(m).copied().flatten().map(|level| Screen { monitor: *m, level })).collect()
    }
}

fn lock_unpoisoned<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn spawn_monitor_worker<L>(monitor: isize, slot: Arc<(Mutex<SlotState>, Condvar)>, shared: Arc<Mutex<RefreshState>>, post: Post<Vec<Screen>>, level_fn: L)
where
    L: Fn(isize, Option<isize>, Option<f32>) -> Option<f32> + Send + 'static,
{
    crate::util::thread("brightness-mon", move || loop {
        let (set_req, refresh_req) = {
            let mut st = lock_unpoisoned(&slot.0);
            while st.pending_set.is_none() && st.pending_refresh.is_none() && !st.closed {
                st = slot.1.wait(st).unwrap_or_else(|e| e.into_inner());
            }
            if st.closed {
                break;
            }
            (st.pending_set.take(), st.pending_refresh.take())
        };

        let applied = set_req.and_then(|(mine, v)| level_fn(monitor, mine, Some(v)).map(|_| v));
        if let Some((gen, mine)) = refresh_req {
            let queried = applied.or_else(|| level_fn(monitor, mine, None));
            // Skip writing a stale query if the user already queued a newer slider value on this monitor.
            let has_newer_set = lock_unpoisoned(&slot.0).pending_set.is_some();
            if !has_newer_set {
                let screens = {
                    let mut st = lock_unpoisoned(&shared);
                    if st.generation != gen {
                        None
                    } else {
                        st.levels.insert(monitor, queried);
                        Some(st.snapshot())
                    }
                };
                if let Some(screens) = screens {
                    post(screens);
                }
            }
        }
    });
}

fn brightness_with<M, O, L>(post: Post<Vec<Screen>>, monitors_fn: M, own_fn: O, level_fn: L) -> Sender<Cmd>
where
    M: Fn() -> Vec<crate::util::Monitor> + Send + 'static,
    O: Fn(&[crate::util::Monitor]) -> Option<isize> + Send + 'static,
    L: Fn(isize, Option<isize>, Option<f32>) -> Option<f32> + Send + Clone + 'static,
{
    let (tx, rx) = channel::<Cmd>();
    crate::util::thread("brightness", move || {
        let mut workers: HashMap<isize, Arc<(Mutex<SlotState>, Condvar)>> = HashMap::new();
        let shared = Arc::new(Mutex::new(RefreshState::default()));
        let mut cached_mine: Option<Option<isize>> = None;

        let ensure_worker = |workers: &mut HashMap<isize, Arc<(Mutex<SlotState>, Condvar)>>, m: isize| {
            workers
                .entry(m)
                .or_insert_with(|| {
                    let slot = Arc::new((Mutex::new(SlotState::default()), Condvar::new()));
                    spawn_monitor_worker(m, Arc::clone(&slot), Arc::clone(&shared), Arc::clone(&post), level_fn.clone());
                    slot
                })
                .clone()
        };

        while let Ok(first) = rx.recv() {
            // Coalesce burst commands: keep latest value per monitor and at most one refresh.
            let (mut look, mut set) = (false, vec![]);
            for c in std::iter::once(first).chain(rx.try_iter()) {
                match c {
                    Cmd::Refresh => look = true,
                    Cmd::Set(m, v) => {
                        set.retain(|s: &(isize, f32)| s.0 != m);
                        set.push((m, v.clamp(0.0, 1.0)));
                    }
                }
            }

            if !set.is_empty() {
                let mine = *cached_mine.get_or_insert_with(|| own_fn(&monitors_fn()));
                for (m, v) in set {
                    {
                        let mut st = lock_unpoisoned(&shared);
                        if st.order.contains(&m) {
                            st.levels.insert(m, Some(v));
                        }
                    }
                    let slot = ensure_worker(&mut workers, m);
                    let mut st = lock_unpoisoned(&slot.0);
                    st.pending_set = Some((mine, v));
                    slot.1.notify_one();
                }
            }

            if look {
                let all = monitors_fn();
                let mine = own_fn(&all);
                cached_mine = Some(mine);
                let ids: Vec<isize> = all.iter().map(|m| m.id).collect();
                // Shut down workers for monitors that were unplugged so no idle threads leak.
                workers.retain(|m, slot| {
                    let keep = ids.contains(m);
                    if !keep {
                        lock_unpoisoned(&slot.0).closed = true;
                        slot.1.notify_all();
                    }
                    keep
                });
                let gen = {
                    let mut st = lock_unpoisoned(&shared);
                    st.generation = st.generation.wrapping_add(1);
                    st.order = ids.clone();
                    st.levels.retain(|m, _| ids.contains(m));
                    st.generation
                };
                if ids.is_empty() {
                    post(vec![]);
                } else {
                    for m in ids {
                        let slot = ensure_worker(&mut workers, m);
                        let mut st = lock_unpoisoned(&slot.0);
                        st.pending_refresh = Some((gen, mine));
                        slot.1.notify_one();
                    }
                }
            }
        }

        for slot in workers.values() {
            lock_unpoisoned(&slot.0).closed = true;
            slot.1.notify_all();
        }
    });
    tx
}

pub fn brightness(post: Post<Vec<Screen>>) -> Sender<Cmd> {
    brightness_with(post, crate::util::monitors, |all| own_panel(all, built_in_names().as_deref()), level)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn screen(id: isize, name: &str, primary: bool) -> crate::util::Monitor {
        crate::util::Monitor { id, name: name.into(), x: 0, y: 0, w: 1920, h: 1200, scale: 1.0, primary }
    }
    #[test]
    fn the_laptop_panel_need_not_be_the_main_screen() {
        let desk = [screen(1, "D2", true), screen(2, "D1", false)];
        assert_eq!(own_panel(&desk, Some(&["D1".to_string()])), Some(2));
        assert_eq!(own_panel(&desk, Some(&[])), None, "lid shut, or a desktop computer");
        assert_eq!(own_panel(&desk, None), Some(1));
        assert_eq!(own_panel(&desk[1..], None), Some(2));
        let only = [screen(1, "D1", true)];
        assert_eq!(own_panel(&only, Some(&[])), Some(1), "MUX laptops can report the panel as an external target");
    }
    #[test]
    fn brightness_of_an_hdr_screen_is_that_of_the_windows_slider() {
        assert_eq!((level_of(1000), level_of(3500), level_of(6000)), (0.0, 0.5, 1.0));
        assert_eq!((white_of(0.0), white_of(0.5), white_of(1.0)), (1000, 3500, 6000));
        assert_eq!((level_of(0), level_of(9000), white_of(-1.0), white_of(2.0)), (0.0, 1.0, 1000, 6000));
        for n in 0..=100 {
            assert_eq!(white_of(level_of(1000 + 50 * n)), 1000 + 50 * n);
        }
    }
    #[test]
    fn panel_brightness_follows_policy_and_power_source() {
        assert_eq!((panel_level([1, 30, 70], Some(true)), panel_level([1, 30, 70], Some(false)), panel_level([1, 30, 70], None)), (0.3, 0.3, 0.3));
        assert_eq!((panel_level([2, 30, 70], Some(true)), panel_level([2, 30, 70], Some(false)), panel_level([2, 30, 70], None)), (0.7, 0.7, 0.7));
        assert_eq!((panel_level([3, 30, 70], Some(true)), panel_level([3, 30, 70], Some(false)), panel_level([3, 30, 70], None)), (0.3, 0.7, 0.3));
        assert_eq!((panel_level([1, 150, 20], Some(false)), panel_level([2, 20, 255], Some(true))), (1.0, 1.0));
        assert_eq!((panel_level([3, 200, 120], Some(true)), panel_level([3, 200, 120], Some(false)), panel_level([3, 200, 120], None)), (1.0, 1.0, 1.0));
    }
    #[test]
    fn there_is_a_way_to_read_the_mode() {
        let (read, _) = modes().unwrap();
        assert_eq!(unsafe { read(&mut GUID::zeroed()) }, 0);
    }
    #[test]
    fn structures_have_the_size_windows_expects() {
        assert_eq!((size_of::<ColorInfo>(), size_of::<SetWhite>()), (36, 28));
    }

    #[test]
    fn slow_external_monitor_does_not_block_fast_panel() {
        use std::time::Duration;
        let (ext_entered_tx, ext_entered_rx) = channel();
        let (ext_release_tx, ext_release_rx) = channel();
        let ext_release = Arc::new(Mutex::new(ext_release_rx));
        let (fast_done_tx, fast_done_rx) = channel();

        let tx = brightness_with(
            Arc::new(|_| {}),
            || vec![screen(1, "D1", true), screen(2, "D2", false)],
            |_| Some(1),
            move |m, _, set| {
                let v = set?;
                if m == 2 {
                    let _ = ext_entered_tx.send(());
                    let _ = lock_unpoisoned(&ext_release).recv_timeout(Duration::from_secs(2));
                } else if m == 1 {
                    let _ = fast_done_tx.send(v);
                }
                Some(v)
            },
        );

        tx.send(Cmd::Set(2, 0.2)).unwrap();
        ext_entered_rx.recv_timeout(Duration::from_secs(2)).expect("external worker entered");
        tx.send(Cmd::Set(1, 0.9)).unwrap();
        let fast = fast_done_rx.recv_timeout(Duration::from_millis(500)).expect("fast panel must not wait on slow external DDC/CI");
        assert!((fast - 0.9).abs() < 1e-6);
        let _ = ext_release_tx.send(());
        drop(tx);
    }

    #[test]
    fn rapid_sets_coalesce_to_latest_value_per_monitor() {
        use std::time::Duration;
        let (first_entered_tx, first_entered_rx) = channel();
        let (release_tx, release_rx) = channel();
        let release = Arc::new(Mutex::new(release_rx));
        let (applied_tx, applied_rx) = channel();
        let first_seen = Arc::new(AtomicBool::new(false));

        let tx = brightness_with(
            Arc::new(|_| {}),
            || vec![screen(2, "D2", false)],
            |_| None,
            move |m, _, set| {
                let v = set?;
                assert_eq!(m, 2);
                if !first_seen.swap(true, Ordering::SeqCst) {
                    let _ = first_entered_tx.send(());
                    let _ = lock_unpoisoned(&release).recv_timeout(Duration::from_secs(2));
                }
                let _ = applied_tx.send(v);
                Some(v)
            },
        );

        tx.send(Cmd::Set(2, 0.1)).unwrap();
        first_entered_rx.recv_timeout(Duration::from_secs(2)).expect("first call entered");
        for v in [0.2, 0.3, 0.4, 0.85] {
            tx.send(Cmd::Set(2, v)).unwrap();
        }
        // Give coordinator a brief moment to fold all queued sends into SlotState before releasing.
        std::thread::sleep(Duration::from_millis(30));
        let _ = release_tx.send(());

        let first = applied_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let second = applied_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!((first - 0.1).abs() < 1e-6);
        assert!((second - 0.85).abs() < 1e-6);
        assert!(applied_rx.recv_timeout(Duration::from_millis(100)).is_err(), "intermediate values must be coalesced");
        drop(tx);
    }

    #[test]
    fn refresh_runs_per_monitor_without_stale_overwrite() {
        use std::time::Duration;
        let (ext_entered_tx, ext_entered_rx) = channel();
        let (ext_release_tx, ext_release_rx) = channel();
        let ext_release = Arc::new(Mutex::new(ext_release_rx));
        let (post_tx, post_rx) = channel();
        let (fast_set_tx, fast_set_rx) = channel();

        let tx = brightness_with(
            Arc::new(move |v| {
                let _ = post_tx.send(v);
            }),
            || vec![screen(1, "D1", true), screen(2, "D2", false)],
            |_| Some(1),
            move |m, _, set| match (m, set) {
                (1, None) => Some(0.5),
                (1, Some(v)) => {
                    let _ = fast_set_tx.send(v);
                    Some(v)
                }
                (2, None) => {
                    let _ = ext_entered_tx.send(());
                    let _ = lock_unpoisoned(&ext_release).recv_timeout(Duration::from_secs(2));
                    Some(0.4)
                }
                (_, Some(v)) => Some(v),
                _ => None,
            },
        );

        tx.send(Cmd::Refresh).unwrap();
        ext_entered_rx.recv_timeout(Duration::from_secs(2)).expect("external refresh started");
        let first_post = post_rx.recv_timeout(Duration::from_millis(500)).expect("fast monitor must report before slow external finishes");
        assert_eq!(first_post, vec![Screen { monitor: 1, level: 0.5 }]);

        tx.send(Cmd::Set(1, 0.9)).unwrap();
        assert!((fast_set_rx.recv_timeout(Duration::from_millis(500)).unwrap() - 0.9).abs() < 1e-6);

        let _ = ext_release_tx.send(());
        let final_post = post_rx.recv_timeout(Duration::from_secs(2)).expect("external monitor reported");
        assert_eq!(final_post, vec![Screen { monitor: 1, level: 0.9 }, Screen { monitor: 2, level: 0.4 }]);
        drop(tx);
    }
}
