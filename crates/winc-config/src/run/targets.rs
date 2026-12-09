//! 应用目标：项目中构建应用的模块（Android、iOS、桌面、网页），运行它们的设备，以及每个平台在
//! 终端面板的下拉菜单中提供的命令（运行、打包）和项目的同步。
//!
//! 识别只读取项目文件（`settings.gradle(.kts)` 和各模块的构建文件、Xcode 项目、`package.json`），
//! 不执行任何程序；设备由 [`devices::discover_devices`] 在后台列出。命令都交给 AppPad 自带的脚本
//! `apppad.sh`：启动前把脚本写到配置目录，路径放在环境变量 [`RUN_SCRIPT_VARIABLE`] 中（见
//! [`run_script`]），选中的设备放在 [`DEVICE_VARIABLE`] 中。
//!
//! 下拉菜单只列选中的设备所属平台的命令，而且项目中要有这个平台的模块：选这台 Mac 时只有桌面应用的
//! 命令，选 Chrome 时只有网页的命令。

use std::path::{Path, PathBuf};

use super::RunConfig;

pub mod devices;
mod gradle;
mod node;
mod xcode;

#[cfg(test)]
mod tests;

/// 运行配置调用的脚本。
const SCRIPT: &str = include_str!("targets/apppad.sh");

/// 命令中代表脚本路径的环境变量。
pub const RUN_SCRIPT_VARIABLE: &str = "APPPAD_RUN";

/// 交给脚本的选中的设备（[`devices::Device::id`]）。
pub const DEVICE_VARIABLE: &str = "APPPAD_DEVICE";

/// 交给脚本的选中的设备的名字，用于输出。
pub const DEVICE_NAME_VARIABLE: &str = "APPPAD_DEVICE_NAME";

/// 交给脚本的模块（Gradle 路径、Xcode 项目或 `package.json` 所在的目录）。
const MODULE_VARIABLE: &str = "APPPAD_MODULE";

/// 同步命令的标识：不属于任何平台，由标签栏上的同步按钮运行，不在下拉菜单中。
pub const SYNC_ID: &str = "sync";

/// 应用运行的平台。顺序即默认选择设备时的先后。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Platform {
    /// Android 手机、平板和模拟器。
    Android,
    /// iPhone、iPad 和模拟器。
    Ios,
    /// 这台电脑上的桌面应用。
    Desktop,
    /// 浏览器中的网页应用。
    Web,
}

impl Platform {
    /// 全部平台，按 [`Platform`] 的顺序。
    pub const ALL: [Platform; 4] = [
        Platform::Android,
        Platform::Ios,
        Platform::Desktop,
        Platform::Web,
    ];

    /// 脚本中和命令标识中的写法。
    pub fn id(self) -> &'static str {
        match self {
            Platform::Android => "android",
            Platform::Ios => "ios",
            Platform::Desktop => "desktop",
            Platform::Web => "web",
        }
    }

    /// 菜单中的名字。
    pub fn label(self) -> &'static str {
        match self {
            Platform::Android => "Android",
            Platform::Ios => "iOS",
            Platform::Desktop => "Desktop",
            Platform::Web => "Web",
        }
    }
}

/// 项目中构建应用的一个模块。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppModule {
    /// 模块构建的应用运行在哪个平台。
    pub platform: Platform,
    /// 交给脚本的模块：Gradle 路径（`:androidApp`）、相对于项目的 Xcode 项目或工作区路径，或
    /// `package.json` 所在的目录（`.` 是项目本身）。
    pub path: String,
    /// 怎样构建。
    pub build: Build,
}

impl AppModule {
    /// 菜单中区分同一平台的几个模块时用的名字。
    pub fn name(&self) -> &str {
        let path = self.path.trim_start_matches(':');
        let path = path
            .rsplit(['/', ':'])
            .find(|part| !part.is_empty())
            .unwrap_or(path);
        path.split('.').next().unwrap_or(path)
    }
}

/// 模块的构建方式。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Build {
    /// Gradle 模块；网页模块记下 Kotlin 的目标（`wasmJs` 或 `js`）。
    Gradle {
        /// 网页模块的 Kotlin 目标；其他模块为 `None`。
        web_target: Option<&'static str>,
    },
    /// Xcode 项目或工作区。
    Xcode,
    /// `package.json` 的脚本：包管理器（`npm`、`pnpm`、`yarn`、`bun`），运行和构建用的脚本名。
    Node {
        /// 包管理器。
        manager: &'static str,
        /// 运行用的脚本（可以带参数，如 `tauri dev`）。
        run: String,
        /// 构建用的脚本；没有时不提供构建命令。
        build: Option<String>,
    },
}

/// 平台命令：下拉菜单中的一项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// 标识，如 `run-debug`、`run-desktop`、`run-web`；同一平台有几个模块时后接 `:` 和模块。
    pub id: String,
    /// 所属的平台；同步不属于任何平台。
    pub platform: Option<Platform>,
    /// 是否在选中的设备上运行：要先选好设备。
    pub device: bool,
}

/// 一个平台命令和它的运行配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetConfig {
    /// 命令。
    pub target: Target,
    /// 运行它的配置。
    pub config: RunConfig,
}

/// 项目的应用模块和它们的命令。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppTargets {
    /// 应用模块，按平台排列。
    pub modules: Vec<AppModule>,
    /// 各平台的命令，按平台排列；最后是同步（有可同步的内容时）。
    pub configs: Vec<TargetConfig>,
}

impl AppTargets {
    /// 有模块的平台，按 [`Platform`] 的顺序。
    pub fn platforms(&self) -> Vec<Platform> {
        let mut platforms: Vec<Platform> = self.modules.iter().map(|m| m.platform).collect();
        platforms.sort();
        platforms.dedup();
        platforms
    }
}

/// 各平台的命令：（标识，名字，是否用设备，脚本的参数）。参数中的 `{gradle}`、`{node-run}`、
/// `{node-build}` 按模块的构建方式换成具体的写法。
const COMMANDS: &[(Platform, &str, &str, bool, &str)] = &[
    (
        Platform::Android,
        "run-debug",
        "Run debug",
        true,
        "android run debug",
    ),
    (
        Platform::Android,
        "run-release",
        "Run release",
        true,
        "android run release",
    ),
    (
        Platform::Android,
        "build-bundle",
        "Build bundle",
        false,
        "android bundle release",
    ),
    (
        Platform::Android,
        "build-apk",
        "Build APK",
        false,
        "android apk release",
    ),
    (Platform::Ios, "run-ios", "Run app", true, "ios run"),
    (
        Platform::Desktop,
        "run-desktop",
        "Run app",
        true,
        "desktop run {run}",
    ),
    (
        Platform::Desktop,
        "package-desktop",
        "Package app",
        false,
        "desktop package {build}",
    ),
    (Platform::Web, "run-web", "Run web", true, "web run {run}"),
    (
        Platform::Web,
        "build-web",
        "Build web",
        false,
        "web build {build}",
    ),
];

/// 返回 `root` 中的应用模块和各平台的命令；远端主机上的目录和 Windows 上（没有 `bash`）为空。
pub fn app_targets(root: &Path) -> AppTargets {
    if cfg!(windows) || winc_backend::is_remote(root) {
        return AppTargets::default();
    }
    let mut modules = gradle::modules(root);
    modules.extend(xcode::modules(root));
    modules.extend(node::modules(root));
    modules.sort_by_key(|m| m.platform);
    let mut configs = Vec::new();
    for module in &modules {
        let several = modules
            .iter()
            .filter(|m| m.platform == module.platform)
            .count()
            > 1;
        for &(platform, id, name, device, args) in COMMANDS {
            if platform != module.platform {
                continue;
            }
            let Some(args) = script_args(args, &module.build) else {
                continue;
            };
            let (id, name) = if several {
                (
                    format!("{id}:{}", module.path),
                    format!("{name} · {}", module.name()),
                )
            } else {
                (id.to_owned(), name.to_owned())
            };
            configs.push(TargetConfig {
                target: Target {
                    id,
                    platform: Some(platform),
                    device,
                },
                config: script_config(
                    name,
                    &args,
                    vec![(MODULE_VARIABLE.into(), module.path.clone())],
                ),
            });
        }
    }
    // 只有应用项目和 Gradle 项目有同步，像 IDE 的同步按钮；其他项目的依赖由它们自己的命令安装。
    let steps = if modules.is_empty() && !gradle::is_gradle_project(root) {
        Vec::new()
    } else {
        sync_steps(root, &modules)
    };
    if !steps.is_empty() {
        configs.push(TargetConfig {
            target: Target {
                id: SYNC_ID.to_owned(),
                platform: None,
                device: false,
            },
            config: script_config(
                "Sync".to_owned(),
                &format!("sync {}", steps.join(" ")),
                Vec::new(),
            ),
        });
    }
    AppTargets { modules, configs }
}

/// 把命令表中的参数按模块的构建方式写完整；模块做不了这件事时返回 `None`（如没有 `build` 脚本的
/// 网页项目没有构建命令）。
fn script_args(args: &str, build: &Build) -> Option<String> {
    let (run, package) = match build {
        Build::Gradle { web_target } => {
            let gradle = match web_target {
                Some(target) => format!("gradle {target}"),
                None => "gradle".to_owned(),
            };
            (gradle.clone(), Some(gradle))
        }
        Build::Xcode => (String::new(), None),
        Build::Node {
            manager,
            run,
            build,
        } => (
            format!("node {manager} {run}"),
            build
                .as_ref()
                .map(|script| format!("node {manager} {script}")),
        ),
    };
    if args.contains("{build}") {
        return Some(args.replace("{build}", &package?));
    }
    Some(args.replace("{run}", &run))
}

/// 调用脚本的运行配置：命令里只有脚本的变量名，不含本机的路径。
fn script_config(name: String, args: &str, env: Vec<(String, String)>) -> RunConfig {
    RunConfig {
        name,
        command: format!("bash \"${RUN_SCRIPT_VARIABLE}\" {args}"),
        args: Vec::new(),
        cwd: None,
        env,
    }
}

/// 同步要做的各步（写法见脚本的 `do_sync`）：Gradle 同步，安装 Node 的依赖，CocoaPods、Swift 包和
/// Cargo 的依赖。
fn sync_steps(root: &Path, modules: &[AppModule]) -> Vec<String> {
    let mut steps = Vec::new();
    if gradle::is_gradle_project(root) {
        steps.push("gradle".to_owned());
    }
    let mut node_dirs: Vec<(String, &'static str)> = Vec::new();
    if root.join("package.json").is_file() {
        node_dirs.push((".".to_owned(), node::manager(root)));
    }
    for module in modules {
        if let Build::Node { manager, .. } = module.build
            && !node_dirs.iter().any(|(dir, _)| *dir == module.path)
        {
            node_dirs.push((module.path.clone(), manager));
        }
    }
    steps.extend(
        node_dirs
            .into_iter()
            .map(|(dir, manager)| format!("node:{manager}:{dir}")),
    );
    for module in modules.iter().filter(|m| m.build == Build::Xcode) {
        let dir = Path::new(&module.path)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        if root.join(&dir).join("Podfile").is_file() {
            let dir = dir.to_string_lossy();
            steps.push(format!("pods:{}", if dir.is_empty() { "." } else { &dir }));
        }
    }
    if root.join("Package.swift").is_file() {
        steps.push("swift:.".to_owned());
    }
    if root.join("Cargo.toml").is_file() {
        steps.push("cargo".to_owned());
    }
    steps
}

/// Gradle 项目中是否有应用模块。
pub(super) fn has_gradle_apps(root: &Path) -> bool {
    !cfg!(windows) && !gradle::modules(root).is_empty()
}

/// 识别结果取决于的项目文件：变化时重新识别。
pub(super) fn is_marker(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    let name = relative
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let depth = relative.components().count();
    matches!(
        name,
        "settings.gradle" | "settings.gradle.kts" | "gradlew" | "Podfile"
    ) || (depth <= 3 && matches!(name, "build.gradle" | "build.gradle.kts" | "package.json"))
        || (depth <= 2 && (name.ends_with(".xcodeproj") || name.ends_with(".xcworkspace")))
}

/// 把脚本写到配置目录（内容不同时才写）并返回它的路径；无法确定配置目录或写入失败时返回 `None`。
pub fn run_script() -> Option<PathBuf> {
    let base = crate::files::config_dir().unwrap_or_else(|| std::env::temp_dir().join("apppad"));
    let dir = base.join("run");
    let path = dir.join("apppad.sh");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(SCRIPT) {
        std::fs::create_dir_all(&dir).ok()?;
        crate::files::write_atomic(&path, SCRIPT).ok()?;
    }
    Some(path)
}
