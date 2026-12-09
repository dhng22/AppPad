//! 项目的运行配置（`.winc/run.json`）：在终端面板的标签栏上选择、运行、重新运行和停止，输出显示在
//! 终端标签中。
//!
//! 每个配置最多对应一个标签：再次运行时新标签替换旧标签。程序退出后标签保留，便于查看输出；运行
//! 配置的标签不随现场恢复。没有配置文件时列出从项目文件识别出的命令，不写文件。配置和项目文件都来自
//! 仓库，内容不可信：每个配置第一次运行前和内容改变后都要用户确认（[`RunConfig::approval`]），
//! 只由用户的操作触发运行。
//!
//! 打开的目录和各个附加的目录各有自己的配置，依次列出；配置的工作目录相对于所属的目录。
//!
//! 应用模块的平台命令（见 [`winc_config::targets`]）排在各目录的配置前面：下拉菜单只列选中的设备
//! 所属平台的命令。同一时间只运行一个任务：运行中运行按钮是停止，下拉菜单、同步和选设备都不可用。

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use std::sync::{Arc, Mutex, MutexGuard};
use winc_config::targets::devices::{Device, DeviceKind, Source, default_device};
use winc_config::targets::{
    self, DEVICE_NAME_VARIABLE, DEVICE_VARIABLE, Platform, RUN_SCRIPT_VARIABLE, SYNC_ID, Target,
};
use winc_config::{
    RunConfig, affects_detected_configs, create_run_configs, detected_run_configs,
    load_run_configs, run_configs_path,
};
use winc_i18n::t;
use winc_pty::protocol::ToHelper;

use super::helper::{Integration, Launch, default_shell_applies, environment, launch, os_bytes};
use super::{HeaderHit, TermTab};
use crate::app::NoticeKind;
use crate::app::input::context_menu::menu_below;
use crate::app::input::context_menu::{MenuButton, MenuCommand, MenuEntry, MenuTarget};
use crate::app::lifecycle::alert::AlertButton;
use crate::app::{App, UserEvent};

/// 传给辅助进程的环境变量，每项是（键，值）。
type Env = Vec<(Vec<u8>, Vec<u8>)>;

/// 终端面板标签栏上运行配置的按钮。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunButton {
    /// 配置名和下拉箭头。
    Menu,
    /// 运行；有任务在运行时是停止。
    Start,
    /// 同步项目（Gradle 同步、安装依赖）。
    Sync,
    /// 选择运行的设备。
    Device,
}

/// 一个运行配置和它所属的目录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunEntry {
    /// 配置所属的目录（打开的目录或附加的目录）：相对的工作目录相对于它，用户同意运行的记录
    /// 也按它区分。
    pub folder: PathBuf,
    pub config: RunConfig,
    /// 配置是从项目文件识别出来的，不是写在配置文件里的。
    pub detected: bool,
    /// 平台命令（运行、打包、同步）；项目自己的配置为 `None`。
    pub target: Option<Target>,
}

impl RunEntry {
    /// 在所属目录中区分配置的键：平台命令是 `@` 加它的标识，其他配置是名字。
    pub fn key(&self) -> String {
        match &self.target {
            Some(target) => format!("@{}", target.id),
            None => self.config.name.clone(),
        }
    }

    /// 是否是同一个配置：所属目录和键相同（内容可能已经改了）。
    fn same(&self, folder: &Path, key: &str) -> bool {
        self.folder == folder && self.key() == key
    }

    /// 是否是同步：由同步按钮运行，不在下拉菜单中。
    pub fn is_sync(&self) -> bool {
        self.target
            .as_ref()
            .is_some_and(|target| target.id == SYNC_ID)
    }

    /// 平台命令所属的平台。
    fn platform(&self) -> Option<Platform> {
        self.target.as_ref().and_then(|target| target.platform)
    }
}

/// 窗口中各目录的运行配置。
pub(crate) struct RunConfigs {
    /// 各目录的配置，打开的目录的在前，附加的目录的按添加的顺序在后。
    pub list: Vec<RunEntry>,
    /// 用户选中的配置所属的目录和键（见 [`RunEntry::key`]）；为 `None`、已不存在或不属于当前平台
    /// 时使用菜单中的第一个。
    pub selected: Option<(PathBuf, String)>,
    /// 打开的目录中有应用模块的平台。
    pub platforms: Vec<Platform>,
    /// 列出的设备（只有 `platforms` 的）。
    pub devices: Vec<Device>,
    /// 用户选的设备的标识；为 `None` 或不在 `devices` 中时用默认的（[`default_device`]）。
    pub device: Option<String>,
    /// 是否已经列完过一次设备。
    pub devices_listed: bool,
    /// 后台正在列设备：菜单最后一行显示「正在查找」，标签栏上的设备名还可能变。
    pub scanning: bool,
    /// 后台列设备的进度：各来源的线程写入，界面线程取走（见 [`App::sync_scanned_devices`]）。
    scan: Arc<Mutex<DeviceScan>>,
    /// 界面线程已经取过的 [`DeviceScan::changes`]。
    scan_seen: u64,
    /// 等选中的设备列出来后在界面线程上继续做的事（运行在设备上的命令）。
    device_after: Vec<AfterLoad>,
    /// 测试用：列设备时直接用这些，不运行 `adb`、`xcrun`。
    #[cfg(test)]
    pub test_devices: Vec<Device>,
    /// 测试用：这些来源列设备时先不返回，等 [`App::release_test_source`]，模拟慢的来源。
    #[cfg(test)]
    pub test_held: Vec<Source>,
    /// 上一次报告的问题：文件没有变化时不重复提示。
    problems: Vec<String>,
    /// 向后台发出过几次读取；只采用最后一次的结果。
    loads: u64,
    /// 后台读好的配置的通道：发送端交给工作线程，接收端由界面线程轮询。
    results: (mpsc::Sender<Loaded>, mpsc::Receiver<Loaded>),
    /// 等配置读好后在界面线程上继续做的事（运行、打开菜单）。
    after: Vec<AfterLoad>,
}

impl Default for RunConfigs {
    fn default() -> Self {
        Self {
            list: Vec::new(),
            selected: None,
            platforms: Vec::new(),
            devices: Vec::new(),
            device: None,
            devices_listed: false,
            scanning: false,
            scan: Arc::default(),
            scan_seen: 0,
            device_after: Vec::new(),
            #[cfg(test)]
            test_devices: Vec::new(),
            #[cfg(test)]
            test_held: Vec::new(),
            problems: Vec::new(),
            loads: 0,
            results: mpsc::channel(),
            after: Vec::new(),
        }
    }
}

/// 运行配置读好后在界面线程上继续做的事。
type AfterLoad = Box<dyn FnOnce(&mut App)>;

/// 后台读好的运行配置。
struct Loaded {
    /// 第几次读取，和读的是哪些目录的。
    load: u64,
    folders: Vec<PathBuf>,
    list: Vec<RunEntry>,
    /// 打开的目录中有应用模块的平台。
    platforms: Vec<Platform>,
    /// 遇到的问题，每项是一条完整的提示。
    problems: Vec<String>,
}

/// 后台列设备的进度：各来源（[`Source`]）在各自的线程上列，列好一个写入一个。
#[derive(Debug, Default)]
struct DeviceScan {
    /// 第几次列设备；旧的一次的结果不再写入。
    load: u64,
    /// 各来源最近一次列出的设备，按来源的顺序；重新列时先保留，列好了再换。
    found: Vec<(Source, Vec<Device>)>,
    /// 还没有列好的来源。
    pending: Vec<Source>,
    /// 每写入一次加一，界面线程据此知道有没有新的结果。
    changes: u64,
}

/// 锁住列设备的进度；写入的线程中途出错时照样使用（写入只是换掉一项）。
fn lock(scan: &Mutex<DeviceScan>) -> MutexGuard<'_, DeviceScan> {
    scan.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 记下第 `load` 次列设备时来源 `source` 列出的设备 `devices`；已经开始了新的一次时丢弃。
fn record_devices(scan: &Mutex<DeviceScan>, load: u64, source: Source, devices: Vec<Device>) {
    let mut scan = lock(scan);
    if scan.load != load {
        return;
    }
    match scan.found.iter_mut().find(|(s, _)| *s == source) {
        Some((_, found)) => *found = devices,
        None => {
            scan.found.push((source, devices));
            scan.found.sort_by_key(|(source, _)| *source);
        }
    }
    scan.pending.retain(|s| *s != source);
    scan.changes += 1;
}

/// 设备菜单和标签栏上表示设备 `device` 的图标：手机、平板、电脑或浏览器。
pub(crate) fn device_icon(device: Option<&Device>) -> crate::icons::Icon {
    use crate::icons::Icon;
    match device.map(|device| (device.platform, device.kind)) {
        Some((_, DeviceKind::Tablet)) => Icon::Tablet,
        Some((_, DeviceKind::Computer) | (Platform::Desktop, _)) => Icon::Monitor,
        Some((_, DeviceKind::Browser) | (Platform::Web, _)) => Icon::Globe,
        _ => Icon::Smartphone,
    }
}

impl RunConfigs {
    /// 当前选中的配置：下拉菜单中的配置里用户选中的，没有时是第一个。
    pub fn current(&self) -> Option<&RunEntry> {
        let shown = self.shown();
        let selected = self.selected.as_ref();
        let chosen = selected.and_then(|(folder, key)| {
            (shown.iter().map(|&i| &self.list[i])).find(|e| e.same(folder, key))
        });
        chosen.or_else(|| shown.first().map(|&i| &self.list[i]))
    }

    /// 下拉菜单中的配置在 `list` 中的下标：当前平台的命令，和项目自己的配置；同步不在其中。
    pub fn shown(&self) -> Vec<usize> {
        let platform = self.platform();
        (self.list.iter().enumerate())
            .filter(|(_, entry)| !entry.is_sync())
            .filter(|(_, entry)| entry.target.is_none() || entry.platform() == platform)
            .map(|(index, _)| index)
            .collect()
    }

    /// 选中的设备：用户选的还在时是它，否则是默认的。
    pub fn device(&self) -> Option<&Device> {
        let chosen = self.device.as_ref();
        let chosen = chosen.and_then(|id| self.devices.iter().find(|d| d.id == *id));
        chosen.or_else(|| default_device(&self.devices))
    }

    /// 当前的平台：选中的设备所属的平台；还没有设备时是项目中的第一个平台。
    pub fn platform(&self) -> Option<Platform> {
        let device = self.device().map(|device| device.platform);
        device.or_else(|| self.platforms.first().copied())
    }

    /// 打开的目录的同步命令。
    pub fn sync(&self) -> Option<&RunEntry> {
        self.list.iter().find(|entry| entry.is_sync())
    }

    /// 返回配置 `entry` 显示的名字：配置来自不止一个目录时前面加上目录名，以「 · 」隔开（与菜单
    /// 副标题中的分隔相同）。
    pub fn label(&self, entry: &RunEntry) -> String {
        let name = entry.config.name.as_str();
        if self.list.iter().all(|e| e.folder == entry.folder) {
            return name.to_owned();
        }
        format!("{} · {name}", winc_editor::display_name(&entry.folder))
    }
}

/// 读取目录 `folders` 中的运行配置，返回各目录的配置和遇到的问题；`folders` 的第一个是打开的
/// 目录。
fn load_folders(folders: &[PathBuf]) -> (Vec<RunEntry>, Vec<Platform>, Vec<String>) {
    let mut entries = Vec::new();
    let mut messages = Vec::new();
    let mut platforms = Vec::new();
    for (i, folder) in folders.iter().enumerate() {
        // 平台命令在前；只有打开的目录决定平台和设备。
        let found = targets::app_targets(folder);
        if i == 0 {
            platforms = found.platforms();
        }
        entries.extend(found.configs.into_iter().map(|item| RunEntry {
            folder: folder.clone(),
            config: item.config,
            detected: true,
            target: Some(item.target),
        }));
        let (mut list, problems) = load_run_configs(folder);
        // 配置文件优先；没有文件时列出识别到的命令。文件存在但为空时尊重用户的选择。
        let detected = !winc_backend::fs::exists(run_configs_path(folder));
        if detected {
            list = detected_run_configs(folder);
        }
        entries.extend(list.into_iter().map(|config| RunEntry {
            folder: folder.clone(),
            config,
            detected,
            target: None,
        }));
        messages.extend(problems.iter().map(|problem| {
            let problem = problem.as_str();
            if i == 0 {
                t!("terminal-run-config-problem", problem = problem).to_owned()
            } else {
                let folder = winc_editor::display_name(folder);
                t!(
                    "terminal-run-config-problem-in",
                    folder = folder,
                    problem = problem
                )
                .to_owned()
            }
        }));
    }
    (entries, platforms, messages)
}

/// 等辅助进程准备好、知道面板尺寸以后要启动的配置。
pub(super) struct RunStart {
    pub(super) entry: RunEntry,
    pub(super) launch: Launch,
    pub(super) env: Env,
    /// 写在输出之前的命令行。
    pub(super) banner: Vec<u8>,
    /// 标签上显示的名字（见 [`RunConfigs::label`]）。
    pub(super) label: String,
    /// 启动后替换的旧标签（编号）。
    pub(super) replaces: Option<u16>,
}

/// 运行命令行用的 shell 属于哪一类：决定启动参数和引号规则。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShellKind {
    Posix,
    PowerShell,
    Cmd,
    /// `wsl.exe`：命令在发行版内由用户的 shell 执行。
    Wsl,
}

/// 按程序名判断 shell 的类别，不认识的按 POSIX shell 处理。
fn shell_kind(program: &[u8]) -> ShellKind {
    let program = String::from_utf8_lossy(program).to_ascii_lowercase();
    let name = program.rsplit(['/', '\\']).next().unwrap_or_default();
    match name.strip_suffix(".exe").unwrap_or(name) {
        "pwsh" | "powershell" => ShellKind::PowerShell,
        "cmd" => ShellKind::Cmd,
        "wsl" => ShellKind::Wsl,
        _ => ShellKind::Posix,
    }
}

/// 给参数加上 `kind` 对应的 shell 的引号，使它按原样传给程序。
fn quote(arg: &str, kind: ShellKind) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c);
    if !arg.is_empty() && arg.chars().all(plain) {
        return arg.to_owned();
    }
    match kind {
        ShellKind::Posix | ShellKind::Wsl => format!("'{}'", arg.replace('\'', r"'\''")),
        ShellKind::PowerShell => format!("'{}'", arg.replace('\'', "''")),
        ShellKind::Cmd => format!("\"{}\"", arg.replace('"', "\"\"")),
    }
}

/// 拼出交给 shell 的命令行：命令加上加了引号的参数。
fn command_line(config: &RunConfig, kind: ShellKind) -> String {
    let mut line = config.command.clone();
    for arg in &config.args {
        line.push(' ');
        line.push_str(&quote(arg, kind));
    }
    line
}

/// 返回启动方式 `launch` 使用的 shell 的类别。
fn launch_kind(launch: &Launch, windows: bool) -> ShellKind {
    match &launch.program {
        Some(program) => shell_kind(program),
        None if windows => ShellKind::PowerShell,
        None => ShellKind::Posix,
    }
}

/// 返回写在输出之前的一行：淡色的命令行，工作目录不是打开的目录时写在后面。
///
/// 这一行带 shell 集成的命令边界标记（OSC 133 `A`、`B`，行尾 `C`），与终端里输入的命令一样
/// 成为一个命令块：滚动时命令行吸顶，程序退出后由辅助进程写入结束标记和退出码。配置来自项目
/// 仓库，控制字符换成空格，不能借此改写终端的内容。
fn banner(config: &RunConfig, kind: ShellKind) -> Vec<u8> {
    let mut line = format!("▶ {}", command_line(config, kind));
    if let Some(cwd) = config.cwd.as_deref().filter(|cwd| *cwd != ".") {
        line.push_str(&format!("  ({cwd})"));
    }
    let line: String = (line.chars())
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    format!("\x1b]133;A\x07\x1b]133;B\x07\x1b[2m{line}\x1b[0m\r\n\x1b]133;C\x07").into_bytes()
}

/// 返回运行 `config` 的启动方式和完整的环境变量；`env` 是继承的环境。
///
/// 命令由用户的 shell 执行，和在终端里输入一样可以使用别名、管道和配置文件设置的 `PATH`。环境变量
/// 不经 `wsl.exe` 传递，在发行版内的命令行中设置。
fn run_launch(
    config: &RunConfig,
    root: &Path,
    shell: Option<&str>,
    windows: bool,
    mut env: Env,
) -> (Launch, Env) {
    let dir = config
        .cwd
        .as_ref()
        .map_or(root.to_path_buf(), |cwd| root.join(cwd));
    let dir = os_bytes(dir.as_os_str());
    // 默认 shell 是本机的命令：目录在 WSL 发行版中时命令在发行版内运行。
    let shell = shell.filter(|_| default_shell_applies(&dir, windows));
    let mut launch = launch(shell, dir, windows, Integration::Off);
    let kind = launch_kind(&launch, windows);
    let mut line = command_line(config, kind);
    let args: Vec<String> = match kind {
        ShellKind::Posix => vec!["-i".into(), "-c".into(), line],
        ShellKind::PowerShell => vec!["-NoLogo".into(), "-Command".into(), line],
        ShellKind::Cmd => vec!["/C".into(), line],
        ShellKind::Wsl => {
            for (key, value) in config.env.iter().rev() {
                line.insert_str(0, &format!("export {key}={}; ", quote(value, kind)));
            }
            let script = r#"exec "${SHELL:-/bin/sh}" -lic "$1""#;
            let args = ["--exec", "sh", "-c", script, "sh"];
            args.into_iter().map(str::to_owned).chain([line]).collect()
        }
    };
    launch.args.extend(args.into_iter().map(String::into_bytes));
    if kind != ShellKind::Wsl {
        for (key, value) in &config.env {
            env.retain(|(old, _)| {
                if windows {
                    !old.eq_ignore_ascii_case(key.as_bytes())
                } else {
                    old != key.as_bytes()
                }
            });
            env.push((key.clone().into_bytes(), value.clone().into_bytes()));
        }
    }
    (launch, env)
}

/// 记录用户同意运行 `config` 时使用的键：同一个文件中的各配置分别记录。
///
/// 名字接在配置文件的路径后面，不用 `Path::join`：名字写成绝对路径时它会取代整个路径，键就
/// 成了别的目录的。
fn trust_key(root: &Path, config: &RunConfig) -> PathBuf {
    let mut key = run_configs_path(root).into_os_string();
    key.push(std::path::MAIN_SEPARATOR_STR);
    key.push(&config.name);
    PathBuf::from(key)
}

/// 平台命令共用的同意记录的名字：命令都由 AppPad 生成，用户同意一次就信任这个目录的全部平台命令。
const TARGETS_TRUST: &str = "@apppad";

/// 平台命令共用的同意记录的内容；命令的写法改变时改它，重新询问。
const TARGETS_APPROVAL: &str = "apppad-targets-1";

/// 返回记录用户同意运行 `entry` 的键和内容。
fn approval_of(entry: &RunEntry) -> (PathBuf, String) {
    if entry.target.is_some() {
        let mut key = run_configs_path(&entry.folder).into_os_string();
        key.push(std::path::MAIN_SEPARATOR_STR);
        key.push(TARGETS_TRUST);
        return (PathBuf::from(key), TARGETS_APPROVAL.to_owned());
    }
    (
        trust_key(&entry.folder, &entry.config),
        entry.config.approval(),
    )
}

/// 平台命令写在输出之前的一行：命令名和设备，代替脚本的命令行（格式同 [`banner`]）。
fn target_banner(name: &str, device: Option<&Device>) -> Vec<u8> {
    let line = match device {
        Some(device) => format!("▶ {name} · {}", device.name),
        None => format!("▶ {name}"),
    };
    let line: String = (line.chars())
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    format!("\x1b]133;A\x07\x1b]133;B\x07\x1b[2m{line}\x1b[0m\r\n\x1b]133;C\x07").into_bytes()
}

impl App {
    /// 在后台重新读取各目录的运行配置；终端模块关着或没有打开目录时清空。
    pub(in crate::app) fn reload_run_configs(&mut self) {
        self.reload_run_configs_then(|_| {});
    }

    /// 同 [`App::reload_run_configs`]，配置读好换上后在界面线程上调用 `after`；期间换了目录时
    /// 不调用。
    fn reload_run_configs_then(&mut self, after: impl FnOnce(&mut App) + 'static) {
        self.run.loads += 1;
        self.run.after.push(Box::new(after));
        let load = self.run.loads;
        let folders = self.run_folders();
        if folders.is_empty() {
            self.run_configs_loaded(Vec::new(), Vec::new(), Vec::new());
            return;
        }
        let sender = self.run.results.0.clone();
        self.spawn_then(UserEvent::RunConfigsLoaded, move || {
            let (list, platforms, problems) = load_folders(&folders);
            let _ = sender.send(Loaded {
                load,
                folders,
                list,
                platforms,
                problems,
            });
        });
    }

    /// 在后台重新列出设备：各来源各自列，列好一个就换上它的设备（见 [`Self::devices_scanned`]），
    /// 之前列出的先留着；已经在列时不重复。项目中没有应用模块时只是清空。
    pub(in crate::app) fn scan_devices(&mut self) {
        if self.run.scanning {
            return;
        }
        let sources = Source::for_platforms(&self.run.platforms);
        let root = self.editor.root().map(Path::to_path_buf);
        let Some(root) = root.filter(|_| !sources.is_empty()) else {
            self.reset_device_scan();
            self.run.devices_listed = true;
            self.finish_device_waits();
            return;
        };
        let load = {
            let mut scan = lock(&self.run.scan);
            scan.load += 1;
            scan.found.retain(|(source, _)| sources.contains(source));
            scan.pending.clone_from(&sources);
            scan.changes += 1;
            scan.load
        };
        self.run.scanning = true;
        // 测试中用给定的设备，不运行 `adb`、`xcrun`。
        #[cfg(test)]
        {
            let _ = root;
            for source in sources
                .into_iter()
                .filter(|s| !self.run.test_held.contains(s))
            {
                let devices = self.run.test_devices.iter();
                let devices = devices.filter(|device| test_source(device) == source);
                record_devices(&self.run.scan, load, source, devices.cloned().collect());
            }
            self.devices_scanned();
        }
        // 列设备要等 `adb`、`xcrun` 结束，每个来源一个线程，互不等待。
        #[cfg(not(test))]
        for source in sources {
            let scan = Arc::clone(&self.run.scan);
            let root = root.clone();
            self.spawn_blocking_then(UserEvent::RunConfigsLoaded, move || {
                record_devices(&scan, load, source, source.discover(&root));
            });
        }
    }

    /// 清空列出的设备，作废还在列的（换了目录、平台变了）。
    fn reset_device_scan(&mut self) {
        let changes = {
            let mut scan = lock(&self.run.scan);
            scan.load += 1;
            scan.found.clear();
            scan.pending.clear();
            scan.changes += 1;
            scan.changes
        };
        self.run.scan_seen = changes;
        self.run.devices.clear();
        self.run.devices_listed = false;
        self.run.scanning = false;
        self.run.device_after.clear();
    }

    /// 取走后台新列出的设备：返回设备或「正在查找」有没有变化。
    ///
    /// 系统菜单打开期间也会调用（见 [`App::open_context_menu`]），只换数据，不重画、不运行。
    pub(in crate::app) fn sync_scanned_devices(&mut self) -> bool {
        let (devices, pending, changes) = {
            let scan = lock(&self.run.scan);
            if scan.changes == self.run.scan_seen {
                return false;
            }
            let found = scan.found.iter().flat_map(|(_, devices)| devices.iter());
            (
                found.cloned().collect::<Vec<_>>(),
                !scan.pending.is_empty(),
                scan.changes,
            )
        };
        self.run.scan_seen = changes;
        let changed = self.run.devices != devices || self.run.scanning != pending;
        self.run.devices = devices;
        self.run.scanning = pending;
        if !pending {
            self.run.devices_listed = true;
        }
        changed
    }

    /// 后台列好一个来源后：换上设备并重画，打开着的窗口内设备菜单换上新的各项，再让等着设备的
    /// 命令看看它的设备到了没有。
    fn devices_scanned(&mut self) {
        if self.sync_scanned_devices() {
            self.refresh_device_popup();
            self.relayout();
            self.request_redraw();
        }
        self.finish_device_waits();
    }

    /// 做等着设备的事；还没等到的会自己再排上。
    fn finish_device_waits(&mut self) {
        for after in std::mem::take(&mut self.run.device_after) {
            after(self);
        }
    }

    /// 窗口内的设备菜单开着时（macOS 以外的平台）换上新的各项。
    fn refresh_device_popup(&mut self) {
        let open = self.overlays.context_menu.as_ref();
        if !open.is_some_and(|menu| menu.target == MenuTarget::RunDevices && menu.popup.is_some()) {
            return;
        }
        let entries = self.run_device_entries();
        let rows = self.popup_rows(&entries, crate::keymap::Context::Other, &mut 0);
        if let Some(menu) = self.overlays.context_menu.as_mut() {
            menu.entries = entries;
            if let Some(level) = menu
                .popup
                .as_mut()
                .and_then(|popup| popup.levels.first_mut())
            {
                level.rows = rows;
            }
        }
    }

    /// 返回读取运行配置的目录：打开的目录在前，其后是附加的目录；终端模块关着时为空。
    fn run_folders(&self) -> Vec<PathBuf> {
        let workspace = self.editor.workspace.as_ref();
        let folders = workspace.filter(|_| self.terminal_enabled()).into_iter();
        folders
            .flat_map(|ws| ws.folders().map(Path::to_path_buf))
            .collect()
    }

    /// 收取后台读好的运行配置：只采用最后一次读取的，期间换了目录的丢弃。
    pub(in crate::app) fn poll_run_configs(&mut self) {
        while let Ok(loaded) = self.run.results.1.try_recv() {
            if loaded.load != self.run.loads {
                continue;
            }
            if self.run_folders() == loaded.folders {
                self.run_configs_loaded(loaded.list, loaded.platforms, loaded.problems);
            } else {
                self.run.after.clear();
            }
        }
        self.devices_scanned();
    }

    /// 换上读好的运行配置，报告其中新出现的问题，再做等着它的事。
    fn run_configs_loaded(
        &mut self,
        list: Vec<RunEntry>,
        platforms: Vec<Platform>,
        problems: Vec<String>,
    ) {
        let changed = self.run.list != list;
        self.run.list = list;
        // 平台变了（打开了别的目录、加了模块）时重新列出设备。
        let changed_platforms = self.run.platforms != platforms;
        if changed_platforms {
            self.run.platforms = platforms;
            self.reset_device_scan();
        }
        if (changed_platforms || !self.run.devices_listed) && !self.run.platforms.is_empty() {
            self.scan_devices();
        }
        if self.run.problems != problems {
            if let Some(problem) = problems.first() {
                self.notify(NoticeKind::Error, problem.clone());
            }
            self.run.problems = problems;
        }
        if changed {
            self.relayout();
            self.request_redraw();
        }
        for after in std::mem::take(&mut self.run.after) {
            after(self);
        }
    }

    /// 打开另一个目录时换上它的运行配置和现场中选中的配置（`run` 是名字，`folder` 是所属的附加
    /// 目录，见 [`App::session_run`]）；读好之前没有配置。
    pub(in crate::app) fn switch_run_configs(
        &mut self,
        run: Option<String>,
        folder: Option<PathBuf>,
        device: Option<String>,
    ) {
        let root = self.editor.root().map(Path::to_path_buf);
        self.run.selected = run
            .zip(folder.or(root))
            .map(|(name, folder)| (folder, name));
        self.run.device = device;
        self.run.problems.clear();
        self.run.list.clear();
        self.run.after.clear();
        self.run.platforms.clear();
        self.reset_device_scan();
        self.reload_run_configs();
    }

    /// 窗口建好时读取运行配置和上次选中的配置：启动时恢复的目录不经过 `open_folder_now`。
    pub(in crate::app) fn load_run_configs_for_window(&mut self) {
        let session = self.current_session();
        let run = session.map(|s| (s.run.clone(), s.run_folder.clone(), s.run_device.clone()));
        let (run, folder, device) = run.unwrap_or_default();
        self.switch_run_configs(run, folder, device);
    }

    /// 返回现场中记下的选中的配置：名字，和不在打开的目录中时所属的目录（在打开的目录中时只记
    /// 名字，与只有一个目录时相同）。
    pub(in crate::app) fn session_run(&self) -> (Option<String>, Option<PathBuf>) {
        let Some((folder, name)) = self.run.selected.clone() else {
            return (None, None);
        };
        let root = self.editor.root();
        (
            Some(name),
            (root != Some(folder.as_path())).then_some(folder),
        )
    }

    /// 一批文件变化里有某个目录的运行配置文件时重新读取。
    pub(in crate::app) fn run_configs_changed(&mut self, rescan: bool, paths: &[PathBuf]) {
        let Some(workspace) = &self.editor.workspace else {
            return;
        };
        let affected = |path: &PathBuf| {
            (workspace.folders()).any(|folder| {
                *path == run_configs_path(folder) || affects_detected_configs(folder, path)
            })
        };
        if rescan || paths.iter().any(affected) {
            self.reload_run_configs();
        }
    }

    /// 配置 `entry` 的标签中程序还在运行时返回（标签在第几栏，在那一栏中的下标）。
    fn running_config(&self, entry: &RunEntry) -> Option<(usize, usize)> {
        if self.terminal.crashed {
            return None;
        }
        let (folder, key) = (&entry.folder, entry.key());
        let running = |tab: &TermTab| {
            tab.ended.is_none() && tab.run.as_ref().is_some_and(|r| r.same(folder, &key))
        };
        (0..self.terminal.group_count()).find_map(|at| {
            let index = self.terminal.group_tabs(at).iter().position(running)?;
            Some((at, index))
        })
    }

    /// 正在运行的任务（同一时间只有一个）。
    pub(crate) fn running_task(&self) -> Option<&RunEntry> {
        if self.terminal.crashed {
            return None;
        }
        (0..self.terminal.group_count()).find_map(|at| {
            let tabs = self.terminal.group_tabs(at).iter();
            tabs.filter(|tab| tab.ended.is_none())
                .find_map(|tab| tab.run.as_ref())
        })
    }

    /// 是否有任务在运行：运行按钮是停止，下拉菜单、同步和选设备都不可用。
    pub(crate) fn run_config_running(&self) -> bool {
        self.running_task().is_some()
    }

    /// 运行当前选中的配置，已在运行时结束后重新运行；还没有配置时打开配置文件。
    pub(in crate::app) fn run_current_config(&mut self) {
        if self.remote_has_no_run_configs() {
            return;
        }
        self.reload_run_configs_then(Self::run_loaded_config);
    }

    /// 运行刚读好的配置里当前选中的一个：第一次运行或内容变了时先询问。
    fn run_loaded_config(&mut self) {
        let Some(entry) = self.run.current().cloned() else {
            self.edit_run_configs();
            return;
        };
        self.run_entry(entry);
    }

    /// 运行配置 `entry`：第一次运行或内容变了时先询问。另一个任务在运行时不运行（同一时间只有一个
    /// 任务）；在设备上运行的命令先等设备列好。
    fn run_entry(&mut self, entry: RunEntry) {
        if let Some(running) = self.running_task()
            && !running.same(&entry.folder, &entry.key())
        {
            let name = self.run.label(running);
            self.notify(
                NoticeKind::Warning,
                t!("terminal-run-busy", name = name.as_str()),
            );
            return;
        }
        // 在设备上运行的命令：选中的设备还没列出来、还在列时等它（各来源列好一个就看一次）。
        let device = entry.target.as_ref().is_some_and(|target| target.device);
        let ready = (self.run.device()).is_some_and(|d| Some(d.platform) == entry.platform());
        if device && !ready && (self.run.scanning || !self.run.devices_listed) {
            self.scan_devices();
            if self.run.scanning {
                self.run
                    .device_after
                    .push(Box::new(move |app| app.run_entry(entry)));
                return;
            }
        }
        let (key, approval) = approval_of(&entry);
        let trusted = self.state.command_approved(&key, &approval);
        // 没有窗口（测试）时无法询问，也不会有用户的操作触发运行。
        if trusted || self.window.handle.is_none() {
            self.start_run(entry);
            return;
        }
        let label = self.run.label(&entry);
        let config = &entry.config;
        if entry.target.is_some() {
            let folder = winc_editor::display_name(&entry.folder);
            let message = t!("terminal-run-confirm-targets", folder = folder);
            let detail = t!("terminal-run-confirm-targets-detail");
            let buttons = vec![
                AlertButton::new(t!("terminal-run-confirm-action")),
                AlertButton::cancel(t!("common-cancel")),
            ];
            self.show_alert(&message, detail, buttons, None, move |index, _| {
                (index == 0).then(|| UserEvent::RunApproved(Box::new(entry.clone())))
            });
            return;
        }
        let message = t!("terminal-run-confirm", name = label);
        let mut detail = if entry.detected {
            t!("terminal-run-confirm-detected").to_owned()
        } else {
            t!("terminal-run-confirm-detail").to_owned()
        };
        let command = command_line(config, ShellKind::Posix);
        detail.push_str("\n\n");
        detail.push_str(&t!("terminal-run-confirm-command", command = command));
        if let Some(cwd) = config.cwd.as_deref().filter(|cwd| *cwd != ".") {
            detail.push('\n');
            detail.push_str(&t!("terminal-run-confirm-cwd", cwd = cwd));
        }
        for (key, value) in &config.env {
            detail.push('\n');
            let variable = format!("{key}={value}");
            detail.push_str(&t!("terminal-run-confirm-env", variable = variable));
        }
        // 运行不是破坏性操作，按钮用普通样式。
        let buttons = vec![
            AlertButton::new(t!("terminal-run-confirm-action")),
            AlertButton::cancel(t!("common-cancel")),
        ];
        self.show_alert(&message, &detail, buttons, None, move |index, _| {
            (index == 0).then(|| UserEvent::RunApproved(Box::new(entry.clone())))
        });
    }

    /// 确认框上同意运行 `entry`：记下来，内容不变时不再询问。
    pub(crate) fn approved_run(&mut self, entry: RunEntry) {
        let (key, approval) = approval_of(&entry);
        self.update_state(move |state| state.approve_command_only(&key, &approval));
        self.start_run(entry);
    }

    /// 启动 `entry`：还在运行时先停止，退出后再启动；已退出的标签被新标签替换。
    pub(in crate::app) fn start_run(&mut self, entry: RunEntry) {
        // 辅助进程退出了：先恢复其他标签，运行配置的旧标签随之消失。
        if self.terminal.crashed {
            self.restart_terminal_tab();
        }
        // 这个配置的标签在别的栏里：改用那一栏，在原来的标签里重新运行。
        let (folder, key) = (&entry.folder, entry.key());
        let has = |tab: &TermTab| tab.run.as_ref().is_some_and(|run| run.same(folder, &key));
        let column = (0..self.terminal.group_count())
            .find(|&at| self.terminal.group_tabs(at).iter().any(has));
        if let Some(at) = column {
            self.focus_terminal_group(at);
        }
        let t = &mut self.terminal;
        let old = (t.tabs.iter().enumerate())
            .find(|(_, tab)| has(tab))
            .map(|(index, tab)| (index, tab.id, tab.ended.is_none()));
        if let Some((index, id, true)) = old {
            t.active = index;
            t.tabs[index].rerun = true;
            // 退出后按这一次的配置启动：配置文件在运行期间可能已修改。
            t.tabs[index].run = Some(entry);
            if let Some(client) = &t.client {
                client.send(&ToHelper::Stop { tab: id });
            }
            self.drop_other_tab_state();
            self.reveal_run_panel();
            return;
        }
        // 运行配置不经过交互式 shell 的集成脚本，不涉及 Python 环境的加载。
        let prompt = self.config.terminal_prompt != Some(false);
        let mut env = environment(prompt, &super::python::TermPython::Found);
        // 平台命令调用 AppPad 自带的脚本：运行前写好，路径和选中的设备经环境变量交给命令。
        let mut device = None;
        if let Some(target) = &entry.target {
            let Some(script) = targets::run_script() else {
                self.notify(NoticeKind::Error, t!("terminal-run-script-failed"));
                return;
            };
            let mut set = |key: &str, value: Vec<u8>| {
                let key = key.as_bytes().to_vec();
                env.retain(|(old, _)| *old != key);
                env.push((key, value));
            };
            set(RUN_SCRIPT_VARIABLE, os_bytes(script.as_os_str()));
            if target.device {
                let chosen = self
                    .run
                    .device()
                    .filter(|d| Some(d.platform) == target.platform);
                let Some(chosen) = chosen.cloned() else {
                    self.notify(NoticeKind::Error, t!("terminal-run-no-device"));
                    return;
                };
                set(DEVICE_VARIABLE, chosen.id.clone().into_bytes());
                set(DEVICE_NAME_VARIABLE, chosen.name.clone().into_bytes());
                device = Some(chosen);
            }
        }
        let shell = self.config.terminal_shell.as_deref();
        let config = &entry.config;
        let (launch, env) = run_launch(config, &entry.folder, shell, cfg!(windows), env);
        let banner = match &entry.target {
            Some(_) => target_banner(&config.name, device.as_ref()),
            None => banner(config, launch_kind(&launch, cfg!(windows))),
        };
        let label = self.run.label(&entry);
        self.terminal.run_queue.push(RunStart {
            entry,
            launch,
            env,
            banner,
            label,
            replaces: old.map(|(_, id, _)| id),
        });
        self.reveal_run_panel();
    }

    /// 显示终端面板并启动辅助进程。焦点留在原处，不打断正在进行的编辑。
    fn reveal_run_panel(&mut self) {
        self.ensure_terminal_panel_group();
        self.reveal_terminal_dock(super::Dock::Primary);
        self.set_terminal_open(true);
        self.hide_aux_tab(super::Dock::Primary);
        if self.terminal.height <= 0.0 {
            self.terminal.height = super::DEFAULT_HEIGHT;
        }
        self.start_terminal();
        self.terminal_activated();
        self.relayout();
        self.request_redraw();
    }

    /// 停止正在运行的任务，标签保留。
    pub(in crate::app) fn stop_current_config(&mut self) {
        if let Some(entry) = self.running_task().cloned() {
            self.stop_config(&entry);
        }
    }

    /// 停止配置 `entry`，标签保留。
    fn stop_config(&mut self, entry: &RunEntry) {
        let Some((at, index)) = self.running_config(entry) else {
            return;
        };
        self.with_terminal_group(at, |app| {
            let t = &mut app.terminal;
            t.tabs[index].rerun = false;
            t.tabs[index].stopped = true;
            if let Some(client) = &t.client {
                client.send(&ToHelper::Stop {
                    tab: t.tabs[index].id,
                });
            }
        });
    }

    /// 按下运行配置的按钮。有任务在运行时运行按钮是停止，下拉菜单、同步和选设备都不响应。
    pub(crate) fn press_run_button(&mut self, button: RunButton) {
        let busy = self.run_config_running();
        match button {
            RunButton::Start if busy => self.stop_current_config(),
            RunButton::Start => self.run_current_config(),
            _ if busy => {}
            RunButton::Menu => self.reload_run_configs_then(|app| {
                let at = app.run_button_menu_at(RunButton::Menu);
                if let Some(at) = at {
                    app.open_button_menu(MenuButton::RunConfigs, MenuTarget::RunConfigs, at);
                }
            }),
            RunButton::Sync => self.run_sync(),
            RunButton::Device => {
                // 立即打开菜单：已经列出的设备先显示，同时在后台重新列，列到的随到随补，菜单最后
                // 一行是「正在查找」。
                self.scan_devices();
                if let Some(at) = self.run_button_menu_at(RunButton::Device) {
                    self.open_button_menu(MenuButton::RunDevices, MenuTarget::RunDevices, at);
                }
            }
        }
    }

    /// 标签栏上按钮 `button` 下方弹出菜单的位置；按钮不在时为 `None`。
    fn run_button_menu_at(&self, button: RunButton) -> Option<(f32, f32)> {
        let hit = HeaderHit::Run(button);
        let found = self.hits.terminal.iter().find(|(_, h)| *h == hit);
        found.map(|&(rect, _)| menu_below(rect))
    }

    /// 同步打开的目录（Gradle 同步、安装依赖）：和运行一样是一个任务。
    pub(in crate::app) fn run_sync(&mut self) {
        if self.remote_has_no_run_configs() {
            return;
        }
        self.reload_run_configs_then(|app| {
            if let Some(entry) = app.run.sync().cloned() {
                app.run_entry(entry);
            }
        });
    }

    /// 选中第 `index` 个配置。
    pub(in crate::app) fn select_run_config(&mut self, index: usize) {
        if let Some(entry) = self.run.list.get(index) {
            self.run.selected = Some((entry.folder.clone(), entry.key()));
            self.remember_session();
        }
    }

    /// 运行配置菜单的各项：当前平台的命令在前；各目录的配置之间、平台命令和项目自己的配置之间以
    /// 分隔线隔开，最后是编辑配置。
    pub(in crate::app) fn run_menu_entries(&self) -> Vec<MenuEntry> {
        let mut entries = Vec::new();
        let mut last: Option<&RunEntry> = None;
        for i in self.run.shown() {
            let entry = &self.run.list[i];
            let apart = last.is_some_and(|last| {
                last.folder != entry.folder || last.target.is_some() != entry.target.is_some()
            });
            if apart {
                entries.push(MenuEntry::Separator);
            }
            entries.push(MenuEntry::Item(MenuCommand::RunSelect(i), true));
            last = Some(entry);
        }
        if !entries.is_empty() {
            entries.push(MenuEntry::Separator);
        }
        entries.push(MenuEntry::Item(MenuCommand::RunEdit, true));
        entries
    }

    /// 设备菜单的各项：各平台的设备之间以分隔线隔开；不能用的设备（没有授权、离线）列出但不能选。
    pub(in crate::app) fn run_device_entries(&self) -> Vec<MenuEntry> {
        let mut entries = Vec::new();
        for (i, device) in self.run.devices.iter().enumerate() {
            if i > 0 && self.run.devices[i - 1].platform != device.platform {
                entries.push(MenuEntry::Separator);
            }
            entries.push(MenuEntry::Item(MenuCommand::RunDevice(i), device.ready));
        }
        // 还在列时最后一行是「正在查找」（系统菜单上转圈），列完了一台也没有时说明没有找到。
        if self.run.scanning {
            entries.push(MenuEntry::Separator);
            entries.push(MenuEntry::Item(MenuCommand::RunDevicesLoading, false));
        } else if entries.is_empty() {
            entries.push(MenuEntry::Item(MenuCommand::RunNoDevices, false));
        }
        entries
    }

    /// 选中第 `index` 台设备：下拉菜单换成它所属平台的命令。
    pub(in crate::app) fn select_run_device(&mut self, index: usize) {
        if let Some(device) = self.run.devices.get(index) {
            self.run.device = Some(device.id.clone());
            self.remember_session();
            self.relayout();
            self.request_redraw();
        }
    }

    /// 现场中记下的选中的设备。
    pub(in crate::app) fn session_run_device(&self) -> Option<String> {
        self.run.device.clone()
    }

    /// 打开的目录在远端主机上时提示没有运行配置并返回 `true`：配置中的命令只在本机的终端里运行。
    fn remote_has_no_run_configs(&mut self) -> bool {
        let remote = self.editor.root().is_some_and(winc_backend::is_remote);
        if remote {
            self.notify(NoticeKind::Warning, t!("terminal-run-remote"));
        }
        remote
    }

    /// 打开当前配置所属目录（没有配置时是打开的目录）的运行配置文件，不存在时先用示例新建：这是
    /// 唯一往项目里写文件的地方，由用户的操作触发。
    pub(in crate::app) fn edit_run_configs(&mut self) {
        if self.remote_has_no_run_configs() {
            return;
        }
        let current = self.run.current().map(|entry| entry.folder.clone());
        let Some(folder) = current.or_else(|| self.editor.root().map(Path::to_path_buf)) else {
            return;
        };
        match create_run_configs(&folder) {
            Ok(created) => {
                self.open_path(&run_configs_path(&folder));
                // 刚生成的命令来自 Winc，文件也已打开在用户面前。
                self.reload_run_configs_then(move |app| {
                    if created {
                        app.trust_run_configs(&folder);
                    }
                });
            }
            Err(error) => {
                self.notify(
                    NoticeKind::Error,
                    t!("terminal-run-create-failed", error = error.to_string()),
                );
            }
        }
    }

    /// 保存了文档 `id`：是某个目录的运行配置文件时重新读取，并视为用户已经看过其中的命令，运行时
    /// 不再询问。
    pub(in crate::app) fn run_file_saved(&mut self, id: winc_editor::DocumentId) {
        let doc = self.editor.document(id).and_then(|doc| doc.path.as_ref());
        let folder = (self.run_folders().into_iter())
            .find(|folder| doc.is_some_and(|doc| *doc == run_configs_path(folder)));
        if let Some(folder) = folder {
            self.reload_run_configs_then(move |app| app.trust_run_configs(&folder));
        }
    }

    /// 记下目录 `folder` 的配置文件中所有配置的内容，运行时不再询问。
    fn trust_run_configs(&mut self, folder: &Path) {
        let trusted: Vec<(PathBuf, String)> = (self.run.list.iter())
            .filter(|entry| entry.folder == folder && entry.target.is_none())
            .map(|entry| (trust_key(folder, &entry.config), entry.config.approval()))
            .collect();
        self.update_state(move |state| {
            for (key, approval) in &trusted {
                state.approve_command_only(key, approval);
            }
        });
    }

    /// 配置 `entry` 的程序是否正在运行。
    pub(crate) fn config_running(&self, entry: &RunEntry) -> bool {
        self.running_config(entry).is_some()
    }

    /// 编号是 `id` 的运行配置标签的程序退出了：不在眼前时用标签上的小点提醒，失败时再提示一声。
    pub(super) fn run_tab_exited(&mut self, id: u16, code: i32) {
        let t = &mut self.terminal;
        let seen = t.group_shown(t.group_at) && t.index_of(id) == Some(t.active);
        let Some(tab) = t.by_id(id).filter(|tab| !tab.stopped && !seen) else {
            return;
        };
        if tab.run.is_none() {
            return;
        }
        let name = tab.name.clone();
        tab.unseen = Some(code != 0);
        if code != 0 {
            self.notify(
                NoticeKind::Error,
                t!("terminal-run-failed", name = name.as_str(), code = code),
            );
        }
    }

    /// 替换已退出的旧标签：新标签放回旧标签的位置，旧标签的终端随之关闭。
    pub(super) fn retire_run_tabs(&mut self, replaced: Vec<(u16, u16)>) {
        for (new, old) in replaced {
            let t = &mut self.terminal;
            let (Some(from), Some(to)) = (t.index_of(new), t.index_of(old)) else {
                continue;
            };
            if let Some(client) = &t.client {
                client.send(&ToHelper::Close { tab: old });
            }
            let tab = t.tabs.remove(from);
            let to = if from < to { to - 1 } else { to };
            t.tabs[to] = tab;
            t.active = to;
            self.forget_terminal_tab(old);
        }
    }
}

#[cfg(all(test, unix))]
impl super::TerminalPanel {
    /// 测试用：等着启动的配置数量。
    pub(crate) fn run_waiting(&self) -> usize {
        self.run_queue.len()
    }
}

mod script;

#[cfg(test)]
mod tests;

#[cfg(test)]
impl App {
    /// 测试用：让先不返回的来源 `source`（见 [`RunConfigs::test_held`]）列好它的设备。
    pub(crate) fn release_test_source(&mut self, source: Source) {
        self.run.test_held.retain(|held| *held != source);
        let load = lock(&self.run.scan).load;
        let devices = self.run.test_devices.iter();
        let devices = devices.filter(|device| test_source(device) == source);
        record_devices(&self.run.scan, load, source, devices.cloned().collect());
        self.devices_scanned();
    }
}

/// 测试中给定的设备 `device` 来自哪个来源。
#[cfg(test)]
fn test_source(device: &Device) -> Source {
    match (device.platform, device.kind) {
        (Platform::Ios, DeviceKind::Emulator | DeviceKind::Off) => Source::Simulators,
        (platform, _) => {
            let sources = Source::for_platforms(&[platform]);
            sources.first().copied().unwrap_or(Source::Host)
        }
    }
}
