use std::path::{Path, PathBuf};

use super::devices::{
    DeviceKind, default_device, parse_adb_devices, parse_devicectl, parse_simulators,
};
use super::gradle::{applies_app_plugin, included};
use super::*;

/// 测试用的项目目录，测试结束时删除。
struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("apppad-targets-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Project(dir)
    }

    fn file(&self, path: &str, text: &str) -> &Self {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        self
    }

    fn root(&self) -> &Path {
        &self.0
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ids(targets: &AppTargets) -> Vec<&str> {
    targets
        .configs
        .iter()
        .map(|c| c.target.id.as_str())
        .collect()
}

#[test]
fn included_projects_are_read_from_both_dialects() {
    let kts = "rootProject.name = \"sol\"\ninclude(\":androidApp\")\ninclude(\n  \":shared\",\n  \":core\"\n)\n// include(\":old\")\n/* include(\":older\") */\nincludeBuild(\"build-logic\")\n";
    assert_eq!(included(kts), [":androidApp", ":shared", ":core"]);
    let groovy = "include ':app', ':lib',\n        ':more'\ninclude ':last'\n";
    assert_eq!(included(groovy), [":app", ":lib", ":more", ":last"]);
}

#[test]
fn app_plugins_are_found_through_aliases() {
    assert!(applies_app_plugin(
        "plugins {\n    alias(libs.plugins.core.android.app)\n}"
    ));
    assert!(applies_app_plugin(
        "plugins { id(\"com.android.application\") }"
    ));
    assert!(applies_app_plugin(
        "apply plugin: 'com.android.application'"
    ));
    assert!(applies_app_plugin(
        "alias(libs.plugins.android.application)"
    ));
    assert!(!applies_app_plugin(
        "alias(libs.plugins.android.application) apply false"
    ));
    assert!(!applies_app_plugin("alias(libs.plugins.android.library)"));
    assert!(!applies_app_plugin("alias(libs.plugins.android.applause)"));
}

/// Compose Multiplatform 项目：Android 应用、桌面应用、Wasm 网页应用和 iOS 的 Xcode 项目，每个平台
/// 有自己的命令，最后是同步。
#[test]
#[cfg(target_os = "macos")]
fn a_multiplatform_project_gets_commands_per_platform() {
    let project = Project::new("kmp");
    project
        .file("gradlew", "")
        .file("settings.gradle.kts", "include(\":androidApp\")\ninclude(\":composeApp\")\n")
        .file("build.gradle.kts", "plugins {\n    alias(libs.plugins.androidApplication) apply false\n}\n")
        .file("androidApp/build.gradle.kts", "plugins { alias(libs.plugins.androidApplication) }\n")
        .file(
            "composeApp/build.gradle.kts",
            "kotlin {\n    wasmJs {\n        browser()\n        binaries.executable()\n    }\n    jvm()\n}\ncompose.desktop {\n    application {\n        mainClass = \"MainKt\"\n    }\n}\n",
        )
        .file("iosApp/iosApp.xcodeproj/project.pbxproj", "productType = \"com.apple.product-type.application\";\nSDKROOT = iphoneos;\n")
        .file("iosApp/Podfile", "");
    let targets = app_targets(project.root());
    assert_eq!(targets.platforms(), Platform::ALL);
    assert_eq!(
        ids(&targets),
        [
            "run-debug",
            "run-release",
            "build-bundle",
            "build-apk",
            "run-ios",
            "run-desktop",
            "package-desktop",
            "run-web",
            "build-web",
            "sync"
        ]
    );
    let config = |id: &str| {
        &targets
            .configs
            .iter()
            .find(|c| c.target.id == id)
            .unwrap()
            .config
    };
    assert_eq!(
        config("run-debug").command,
        "bash \"$APPPAD_RUN\" android run debug"
    );
    assert_eq!(
        config("run-debug").env,
        [("APPPAD_MODULE".to_owned(), ":androidApp".to_owned())]
    );
    assert_eq!(config("run-desktop").name, "Run app");
    assert_eq!(
        config("run-desktop").command,
        "bash \"$APPPAD_RUN\" desktop run gradle"
    );
    assert_eq!(
        config("run-web").command,
        "bash \"$APPPAD_RUN\" web run gradle wasmJs"
    );
    assert_eq!(config("run-ios").env[0].1, "iosApp/iosApp.xcodeproj");
    assert_eq!(
        config("sync").command,
        "bash \"$APPPAD_RUN\" sync gradle pods:iosApp"
    );
    let sync = targets.configs.last().unwrap();
    assert_eq!(sync.target.platform, None);
    assert!(
        targets
            .configs
            .iter()
            .filter(|c| c.target.id.starts_with("run-"))
            .all(|c| c.target.device)
    );
    assert!(
        !targets
            .configs
            .iter()
            .any(|c| c.target.id.starts_with("build-") && c.target.device)
    );
    // Gradle 的通用命令不再列出。
    assert!(
        super::super::detected_run_configs(project.root())
            .iter()
            .all(|c| !c.command.contains("gradlew"))
    );
}

/// 没有应用模块的 Gradle 库项目只有同步；没有 Wrapper 的不算 Gradle 项目。
#[test]
fn libraries_only_sync() {
    let project = Project::new("lib");
    project
        .file("settings.gradle.kts", "include(\":core\")\n")
        .file(
            "core/build.gradle.kts",
            "plugins { alias(libs.plugins.android.library) }\n",
        );
    assert_eq!(app_targets(project.root()), AppTargets::default());
    project.file("gradlew", "");
    let targets = app_targets(project.root());
    if cfg!(windows) {
        assert_eq!(targets, AppTargets::default());
    } else {
        assert!(targets.modules.is_empty());
        assert_eq!(ids(&targets), ["sync"]);
    }
}

/// 同一平台有几个模块时命令的标识和名字带上模块。
#[test]
#[cfg(unix)]
fn several_modules_of_a_platform_are_told_apart() {
    let project = Project::new("two");
    let app = "plugins { id(\"com.android.application\") }\n";
    project
        .file("gradlew", "")
        .file("settings.gradle", "include ':app', ':wear'\n")
        .file("app/build.gradle", app)
        .file("wear/build.gradle.kts", app);
    let targets = app_targets(project.root());
    let names: Vec<&str> = targets
        .configs
        .iter()
        .map(|c| c.config.name.as_str())
        .collect();
    assert_eq!(names[..2], ["Run debug · app", "Run release · app"]);
    assert_eq!(targets.configs[4].target.id, "run-debug::wear");
    assert_eq!(targets.configs[4].config.name, "Run debug · wear");
}

/// `package.json` 的网页应用和 Tauri 桌面应用；包管理器看锁文件。
#[test]
#[cfg(unix)]
fn node_web_and_desktop_apps() {
    let project = Project::new("node");
    project
        .file("pnpm-lock.yaml", "")
        .file("package.json", r#"{"scripts": {"dev": "vite", "build": "vite build", "tauri": "tauri"}, "devDependencies": {"vite": "5", "@tauri-apps/cli": "2"}}"#)
        .file("docs/package.json", r#"{"scripts": {"start": "docusaurus start"}, "dependencies": {"@docusaurus/core": "3"}}"#);
    let targets = app_targets(project.root());
    assert_eq!(
        ids(&targets),
        [
            "run-desktop",
            "package-desktop",
            "run-web",
            "build-web",
            "sync"
        ]
    );
    let config = |id: &str| {
        &targets
            .configs
            .iter()
            .find(|c| c.target.id == id)
            .unwrap()
            .config
    };
    assert_eq!(
        config("run-web").command,
        "bash \"$APPPAD_RUN\" web run node pnpm dev"
    );
    assert_eq!(
        config("package-desktop").command,
        "bash \"$APPPAD_RUN\" desktop package node pnpm tauri build"
    );
    assert_eq!(
        config("sync").command,
        "bash \"$APPPAD_RUN\" sync node:pnpm:."
    );
}

#[test]
fn markers_cover_settings_build_files_and_xcode_projects() {
    let root = Path::new("/p");
    assert!(is_marker(root, Path::new("/p/settings.gradle.kts")));
    assert!(is_marker(root, Path::new("/p/composeApp/build.gradle.kts")));
    assert!(is_marker(root, Path::new("/p/iosApp/iosApp.xcodeproj")));
    assert!(is_marker(root, Path::new("/p/web/package.json")));
    assert!(!is_marker(root, Path::new("/p/src/main/kotlin/A.kt")));
    assert!(!is_marker(root, Path::new("/q/settings.gradle")));
}

#[test]
fn adb_devices_are_parsed() {
    let text = "List of devices attached\nf1c527a1               device usb:1-1 product:lmi model:Redmi_K30_Pro device:lmi transport_id:2\nemulator-5554          device product:sdk_gphone64_arm64 model:sdk_gphone64_arm64 transport_id:1\nZY22   unauthorized usb:1-2 transport_id:3\n\n";
    let devices = parse_adb_devices(text);
    assert_eq!(devices.len(), 3);
    assert_eq!(
        devices[0],
        ("f1c527a1".into(), "device".into(), "Redmi K30 Pro".into())
    );
    assert_eq!(devices[2].1, "unauthorized");
}

#[test]
fn simulators_keep_booted_ones_and_the_newest_runtime() {
    let text = r#"{"devices": {
        "com.apple.CoreSimulator.SimRuntime.iOS-18-4": [
            {"udid": "A", "name": "iPhone 16", "state": "Shutdown"},
            {"udid": "B", "name": "iPhone 16 Pro", "state": "Booted"}
        ],
        "com.apple.CoreSimulator.SimRuntime.iOS-26-4": [
            {"udid": "C", "name": "iPhone 17", "state": "Shutdown"}
        ],
        "com.apple.CoreSimulator.SimRuntime.watchOS-11-4": [
            {"udid": "D", "name": "Apple Watch", "state": "Booted"}
        ]
    }}"#;
    let devices = parse_simulators(text);
    let ids: Vec<&str> = devices.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, ["sim:B", "sim:C"]);
    assert_eq!(devices[0].kind, DeviceKind::Emulator);
    assert_eq!(devices[1].kind, DeviceKind::Off);
    assert_eq!(devices[1].detail, "Simulator · iOS 26.4 · not running");
}

#[test]
fn physical_ios_devices_are_parsed() {
    let text = r#"{"result": {"devices": [
        {"hardwareProperties": {"platform": "iOS", "udid": "0001-X", "deviceType": "iPhone"},
         "deviceProperties": {"name": "Hung's iPhone", "osVersionNumber": "26.1"},
         "connectionProperties": {"pairingState": "paired"}},
        {"hardwareProperties": {"platform": "watchOS", "udid": "W"}}
    ]}}"#;
    let devices = parse_devicectl(text);
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].id, "ios:0001-X");
    assert_eq!(devices[0].detail, "iOS 26.1");
    assert!(devices[0].ready);
}

/// 默认选连着的手机，然后是运行中的模拟器、这台电脑、浏览器、没有启动的模拟器；不能用的不选。
#[test]
fn the_default_device_prefers_a_plugged_in_phone() {
    let device = |id: &str, platform, kind, ready| devices::Device {
        id: id.to_owned(),
        name: id.to_owned(),
        detail: String::new(),
        platform,
        kind,
        ready,
    };
    let mut list = vec![
        device("avd:sol", Platform::Android, DeviceKind::Off, true),
        device("browser:Safari", Platform::Web, DeviceKind::Browser, true),
        device("host", Platform::Desktop, DeviceKind::Computer, true),
        device(
            "emulator-5554",
            Platform::Android,
            DeviceKind::Emulator,
            true,
        ),
        device("ZY22", Platform::Android, DeviceKind::Phone, false),
        device("f1c527a1", Platform::Android, DeviceKind::Phone, true),
    ];
    let pick = |list: &[devices::Device]| default_device(list).map(|d| d.id.clone());
    assert_eq!(pick(&list).as_deref(), Some("f1c527a1"));
    list.pop();
    assert_eq!(pick(&list).as_deref(), Some("emulator-5554"));
    list.pop();
    list.pop();
    assert_eq!(pick(&list).as_deref(), Some("host"));
    list.pop();
    assert_eq!(pick(&list).as_deref(), Some("browser:Safari"));
    list.pop();
    assert_eq!(pick(&list).as_deref(), Some("avd:sol"));
    assert_eq!(pick(&[]), None);
}
