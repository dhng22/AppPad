//! 运行应用的设备：Android 手机和模拟器（含没有启动的 AVD）、iOS 设备和模拟器、这台电脑、浏览器。
//!
//! 只列出项目中有模块的平台的设备。列出要运行 `adb`、`xcrun` 等程序，在后台线程中调用；每个程序
//! 都有时限，出了问题的平台不列设备，不影响别的平台。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::Platform;
use crate::json::Json;

/// 一台设备。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// 交给脚本的标识（见 `apppad.sh`）：adb 的序列号、`avd:<名字>`、`sim:<UDID>`、`ios:<UDID>`、
    /// `host`、`browser:<应用名>`。
    pub id: String,
    /// 菜单中的名字。
    pub name: String,
    /// 菜单中名字下面的说明，如「USB · Android 14」「未启动」。
    pub detail: String,
    /// 所属的平台。
    pub platform: Platform,
    /// 种类。
    pub kind: DeviceKind,
    /// 是否可以直接用：没有授权、离线的 Android 设备不能用；没有启动的模拟器启动后能用。
    pub ready: bool,
}

/// 设备的种类，决定图标和默认选择的先后。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    /// 连着的手机。
    Phone,
    /// 连着的平板。
    Tablet,
    /// 正在运行的模拟器。
    Emulator,
    /// 没有启动的模拟器：运行时先启动。
    Off,
    /// 这台电脑。
    Computer,
    /// 浏览器。
    Browser,
}

/// 等一个程序最多等多久。
const TIMEOUT: Duration = Duration::from_secs(6);

/// 设备的一个来源：各自运行各自的工具（`adb`、`xcrun` 等），互不等待，先列好的先显示。
///
/// 顺序就是设备在菜单中的顺序：Android、iOS、这台电脑、浏览器。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    /// 连着的 Android 手机和开着的模拟器（`adb devices`），以及没有开的模拟器（AVD）。
    Android,
    /// 连着的 iPhone、iPad（`xcrun devicectl`，要几秒）。
    Ios,
    /// iOS 模拟器（`xcrun simctl`）。
    Simulators,
    /// 这台电脑。
    Host,
    /// 装了的浏览器。
    Browsers,
}

impl Source {
    /// 项目中有 `platforms` 这些平台的应用时要列的来源，按菜单中的顺序。
    pub fn for_platforms(platforms: &[Platform]) -> Vec<Source> {
        let mut sources: Vec<Source> = (platforms.iter())
            .flat_map(|platform| match platform {
                Platform::Android => &[Source::Android][..],
                Platform::Ios if cfg!(target_os = "macos") => &[Source::Ios, Source::Simulators],
                Platform::Ios => &[],
                Platform::Desktop => &[Source::Host],
                Platform::Web => &[Source::Browsers],
            })
            .copied()
            .collect();
        sources.sort();
        sources.dedup();
        sources
    }

    /// 这一来源的设备所属的平台。
    pub fn platform(self) -> Platform {
        match self {
            Source::Android => Platform::Android,
            Source::Ios | Source::Simulators => Platform::Ios,
            Source::Host => Platform::Desktop,
            Source::Browsers => Platform::Web,
        }
    }

    /// 列出这一来源的设备：会运行外部工具，可能要几秒，在后台线程上调用。
    pub fn discover(self, root: &Path) -> Vec<Device> {
        let xcrun = Path::new("/usr/bin/xcrun");
        match self {
            Source::Android => android(root),
            Source::Ios => physical_ios(xcrun),
            Source::Simulators => {
                let list = ["simctl", "list", "devices", "available", "-j"];
                parse_simulators(&output(xcrun, &list).unwrap_or_default())
            }
            Source::Host => host(),
            Source::Browsers => browsers(),
        }
    }
}

/// 依次列出项目中各平台（`platforms`）可用的设备（见 [`Source`]）。
pub fn discover_devices(root: &Path, platforms: &[Platform]) -> Vec<Device> {
    (Source::for_platforms(platforms).into_iter())
        .flat_map(|source| source.discover(root))
        .collect()
}

/// 没有选过设备或选的设备不在了时默认用的：连着的手机，运行中的模拟器，这台电脑，浏览器，最后是
/// 没有启动的模拟器。
pub fn default_device(devices: &[Device]) -> Option<&Device> {
    let rank = |device: &Device| match (device.kind, device.ready) {
        (_, false) => 9,
        (DeviceKind::Phone | DeviceKind::Tablet, _) => 0,
        (DeviceKind::Emulator, _) => 1,
        (DeviceKind::Computer, _) => 2,
        (DeviceKind::Browser, _) => 3,
        (DeviceKind::Off, _) => 4,
    };
    let best = devices
        .iter()
        .enumerate()
        .min_by_key(|(i, device)| (rank(device), device.platform, *i));
    best.map(|(_, device)| device)
}

/// 运行程序，在时限内结束且成功时返回它的输出。
fn output(program: &Path, args: &[&str]) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < TIMEOUT => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let out = child.wait_with_output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

// ── Android ──────────────────────────────────────────────────────────────────────────────────

/// Android SDK 的位置：项目的 `local.properties`，环境变量，常见的安装位置。
fn android_sdk(root: &Path) -> Option<PathBuf> {
    let local = std::fs::read_to_string(root.join("local.properties")).ok();
    let from_local = local.as_deref().and_then(|text| {
        let line = text
            .lines()
            .rev()
            .find(|line| line.trim_start().starts_with("sdk.dir"))?;
        let value = line.split_once('=')?.1.trim();
        Some(PathBuf::from(
            value.replace("\\:", ":").replace("\\\\", "\\"),
        ))
    });
    let from_env = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .iter()
        .find_map(|key| std::env::var_os(key).map(PathBuf::from));
    let usual = home()
        .into_iter()
        .flat_map(|home| [home.join("Library/Android/sdk"), home.join("Android/Sdk")]);
    from_local
        .into_iter()
        .chain(from_env)
        .chain(usual)
        .find(|dir| dir.join("platform-tools").is_dir())
}

fn android(root: &Path) -> Vec<Device> {
    let Some(sdk) = android_sdk(root) else {
        return Vec::new();
    };
    let adb = sdk.join("platform-tools/adb");
    let mut devices = Vec::new();
    let mut running_avds = Vec::new();
    for (serial, state, model) in
        parse_adb_devices(&output(&adb, &["devices", "-l"]).unwrap_or_default())
    {
        let ready = state == "device";
        if serial.starts_with("emulator-") {
            let avd = output(&adb, &["-s", &serial, "emu", "avd", "name"])
                .and_then(|text| text.lines().next().map(|line| line.trim().to_owned()))
                .filter(|name| !name.is_empty());
            let name = avd
                .as_deref()
                .map_or_else(|| model.clone(), avd_display_name);
            if let Some(avd) = avd {
                running_avds.push(avd);
            }
            devices.push(Device {
                id: serial.clone(),
                detail: format!("Emulator · {serial}"),
                kind: if tablet(&name) {
                    DeviceKind::Tablet
                } else {
                    DeviceKind::Emulator
                },
                name,
                platform: Platform::Android,
                ready,
            });
            continue;
        }
        let props = ready
            .then(|| output(&adb, &["-s", &serial, "shell", "getprop ro.product.marketname; getprop ro.product.model; getprop ro.build.version.release; getprop ro.build.characteristics"]))
            .flatten()
            .unwrap_or_default();
        let mut props = props.lines().map(str::trim);
        let (market, model_prop, release, traits) = (
            props.next().unwrap_or_default(),
            props.next().unwrap_or_default(),
            props.next().unwrap_or_default(),
            props.next().unwrap_or_default(),
        );
        let name = [market, model_prop, model.as_str()]
            .into_iter()
            .find(|n| !n.is_empty())
            .unwrap_or("Android device");
        let detail = match state.as_str() {
            "device" if release.is_empty() => serial.clone(),
            "device" => format!("Android {release} · {serial}"),
            "unauthorized" => "Unauthorized: allow USB debugging on the device".to_owned(),
            other => format!("{other} · {serial}"),
        };
        devices.push(Device {
            id: serial.clone(),
            name: name.to_owned(),
            detail,
            platform: Platform::Android,
            kind: if traits.contains("tablet") {
                DeviceKind::Tablet
            } else {
                DeviceKind::Phone
            },
            ready,
        });
    }
    for avd in avds() {
        if running_avds.contains(&avd) {
            continue;
        }
        let name = avd_display_name(&avd);
        devices.push(Device {
            id: format!("avd:{avd}"),
            detail: "Emulator · not running".to_owned(),
            kind: DeviceKind::Off,
            name,
            platform: Platform::Android,
            ready: true,
        });
    }
    devices
}

/// 解析 `adb devices -l` 的输出：每台设备是（序列号，状态，型号）。
pub(super) fn parse_adb_devices(text: &str) -> Vec<(String, String, String)> {
    let lines = text
        .lines()
        .filter(|line| !line.starts_with("List of devices") && !line.starts_with('*'));
    lines
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let serial = words.next()?.to_owned();
            let state = words.next()?.to_owned();
            let model = words
                .find_map(|word| word.strip_prefix("model:"))
                .unwrap_or_default()
                .replace('_', " ");
            Some((serial, state, model))
        })
        .collect()
}

fn avd_home() -> Option<PathBuf> {
    std::env::var_os("ANDROID_AVD_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(home()?.join(".android/avd")))
}

/// 本机的 AVD 的名字：AVD 目录中的 `<名字>.ini`。
fn avds() -> Vec<String> {
    let Some(dir) = avd_home() else {
        return Vec::new();
    };
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            entry
                .file_name()
                .to_str()?
                .strip_suffix(".ini")
                .map(str::to_owned)
        })
        .collect();
    names.sort();
    names
}

/// AVD 在 Android Studio 中显示的名字（`config.ini` 的 `avd.ini.displayname`），没有时用名字。
fn avd_display_name(avd: &str) -> String {
    let config = avd_home().map(|dir| dir.join(format!("{avd}.avd/config.ini")));
    let text = config
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    let shown = text
        .lines()
        .find_map(|line| line.strip_prefix("avd.ini.displayname="));
    shown.map_or_else(|| avd.replace('_', " "), |name| name.trim().to_owned())
}

fn tablet(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("tablet") || name.contains("pad")
}

// ── iOS ──────────────────────────────────────────────────────────────────────────────────────

/// 连着的 iPhone 和 iPad（`xcrun devicectl list devices`）。
fn physical_ios(xcrun: &Path) -> Vec<Device> {
    let file = std::env::temp_dir().join(format!("apppad-devices-{}.json", std::process::id()));
    let path = file.to_string_lossy().into_owned();
    let listed = output(
        xcrun,
        &[
            "devicectl",
            "list",
            "devices",
            "--quiet",
            "--json-output",
            &path,
        ],
    )
    .is_some();
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let _ = std::fs::remove_file(&file);
    if listed {
        parse_devicectl(&text)
    } else {
        Vec::new()
    }
}

/// 解析 `devicectl list devices --json-output` 的输出：只要配对了的 iOS、iPadOS 设备。
pub(super) fn parse_devicectl(text: &str) -> Vec<Device> {
    let Some(json) = Json::parse(text) else {
        return Vec::new();
    };
    let list = json
        .get("result")
        .and_then(|r| r.get("devices"))
        .and_then(Json::as_array)
        .unwrap_or_default();
    list.iter()
        .filter_map(|device| {
            let hardware = device.get("hardwareProperties")?;
            if hardware.get("platform").and_then(Json::as_str) != Some("iOS") {
                return None;
            }
            let udid = hardware.get("udid").and_then(Json::as_str)?;
            let properties = device.get("deviceProperties");
            let name = properties
                .and_then(|p| p.get("name"))
                .and_then(Json::as_str)
                .unwrap_or("iPhone");
            let version = properties
                .and_then(|p| p.get("osVersionNumber"))
                .and_then(Json::as_str)
                .unwrap_or_default();
            let connection = device.get("connectionProperties");
            let paired = connection
                .and_then(|c| c.get("pairingState"))
                .and_then(Json::as_str)
                == Some("paired");
            let kind = hardware
                .get("deviceType")
                .and_then(Json::as_str)
                .unwrap_or_default();
            Some(Device {
                id: format!("ios:{udid}"),
                name: name.to_owned(),
                detail: if paired {
                    format!("iOS {version}")
                } else {
                    "Not paired: trust this Mac on the device".to_owned()
                },
                platform: Platform::Ios,
                kind: if kind == "iPad" {
                    DeviceKind::Tablet
                } else {
                    DeviceKind::Phone
                },
                ready: paired,
            })
        })
        .collect()
}

/// 解析 `simctl list devices available -j`：只要 iOS 模拟器；启动着的在前，其余只列最新的系统版本的。
pub(super) fn parse_simulators(text: &str) -> Vec<Device> {
    let Some(json) = Json::parse(text) else {
        return Vec::new();
    };
    let Some(runtimes) = json.get("devices").and_then(Json::as_object) else {
        return Vec::new();
    };
    // 键如 `com.apple.CoreSimulator.SimRuntime.iOS-26-4`。
    let mut ios: Vec<(Vec<u32>, String, &[Json])> = runtimes
        .iter()
        .filter_map(|(key, list)| {
            let version = key.rsplit('.').next()?.strip_prefix("iOS-")?;
            let numbers = version.split('-').filter_map(|n| n.parse().ok()).collect();
            Some((numbers, version.replace('-', "."), list.as_array()?))
        })
        .collect();
    ios.sort_by(|a, b| b.0.cmp(&a.0));
    let newest = ios.first().map(|(numbers, _, _)| numbers.clone());
    let mut booted = Vec::new();
    let mut rest = Vec::new();
    for (numbers, version, list) in &ios {
        for device in *list {
            let (Some(udid), Some(name)) = (
                device.get("udid").and_then(Json::as_str),
                device.get("name").and_then(Json::as_str),
            ) else {
                continue;
            };
            let on = device.get("state").and_then(Json::as_str) == Some("Booted");
            if !on && Some(numbers) != newest.as_ref() {
                continue;
            }
            let entry = Device {
                id: format!("sim:{udid}"),
                name: name.to_owned(),
                detail: if on {
                    format!("Simulator · iOS {version}")
                } else {
                    format!("Simulator · iOS {version} · not running")
                },
                platform: Platform::Ios,
                kind: if on {
                    DeviceKind::Emulator
                } else {
                    DeviceKind::Off
                },
                ready: true,
            };
            if on {
                booted.push(entry)
            } else {
                rest.push(entry)
            }
        }
    }
    booted.extend(rest);
    booted
}

// ── Desktop and web ─────────────────────────────────────────────────────────────────────────

/// 这台电脑：名字取系统设置中的电脑名（如「Hung’s Mac mini」）。
fn host() -> Vec<Device> {
    let name = if cfg!(target_os = "macos") {
        output(Path::new("/usr/sbin/scutil"), &["--get", "ComputerName"])
    } else {
        output(Path::new("/bin/hostname"), &[])
    };
    let name = name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
    vec![Device {
        id: "host".to_owned(),
        name: name.unwrap_or_else(|| "This computer".to_owned()),
        detail: "This computer".to_owned(),
        platform: Platform::Desktop,
        kind: DeviceKind::Computer,
        ready: true,
    }]
}

/// 装了的浏览器，Chrome 在前；没找到时用默认浏览器。
fn browsers() -> Vec<Device> {
    const MAC: &[&str] = &[
        "Google Chrome",
        "Safari",
        "Firefox",
        "Microsoft Edge",
        "Arc",
        "Brave Browser",
        "Chromium",
        "Opera",
    ];
    let mut found = Vec::new();
    if cfg!(target_os = "macos") {
        let dirs: Vec<PathBuf> = [
            PathBuf::from("/Applications"),
            PathBuf::from("/System/Cryptexes/App/System/Applications"),
        ]
        .into_iter()
        .chain(home().map(|home| home.join("Applications")))
        .collect();
        for app in MAC {
            if dirs
                .iter()
                .any(|dir| dir.join(format!("{app}.app")).exists())
            {
                found.push(browser(app));
            }
        }
    }
    if found.is_empty() {
        found.push(Device {
            id: "browser:default".to_owned(),
            name: "Default browser".to_owned(),
            detail: "Browser".to_owned(),
            platform: Platform::Web,
            kind: DeviceKind::Browser,
            ready: true,
        });
    }
    found
}

fn browser(app: &str) -> Device {
    Device {
        id: format!("browser:{app}"),
        name: app.to_owned(),
        detail: "Browser".to_owned(),
        platform: Platform::Web,
        kind: DeviceKind::Browser,
        ready: true,
    }
}
