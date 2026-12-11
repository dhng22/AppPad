//! 窗口的模式：开着目录的 normal mode、只是看和记几个文件的 note mode，以及只做 Git 的 git mode。
//!
//! - note mode：单独打开的文件（不在任何开着的目录里，见 `Winc::open_targets`）、程序坞菜单的
//!   「Note Mode」和 `apppad://note` 链接（Note 应用）各开一个这样的窗口。窗口没有目录，因此没有
//!   文件树（见 [`App::has_file_tree`]）；关掉最后一个标签时窗口随之关闭，不回到开始页。在其中打开
//!   目录后转为 normal mode。
//! - git mode：程序坞菜单的「Git Mode」和 `apppad://git` 链接（Git 应用）开的窗口。没有打开仓库时
//!   整个窗口列出本机的全部仓库（见 `app::git::home`）；选中一个后窗口里只有它的 Git 视图，查看
//!   差异时右边才出现编辑区。这种窗口只打开仓库，不记现场、不进最近列表，也不在下次启动时恢复，
//!   和开着同一目录的 normal mode 窗口互不影响。
//!
//! note mode 和 git mode 的窗口默认是小窗口，不跟着来源窗口全屏（见 [`WindowMode::size`]）。

use super::*;

/// 窗口的模式，见模块说明。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowMode {
    /// 普通窗口：开始页或开着目录。
    #[default]
    Normal,
    /// note mode：没有目录，只看、记几个文件。
    Note,
    /// git mode：只列出、打开仓库，窗口里只有 Git 视图。
    Git,
}

impl WindowMode {
    /// 这种模式新开窗口时内容区的大小（逻辑像素）；normal mode 沿用记下的大小，为 `None`。
    ///
    /// 都不小于窗口的最小尺寸（640 × 420）。
    pub fn size(self) -> Option<(f64, f64)> {
        match self {
            WindowMode::Normal => None,
            WindowMode::Note => Some((760.0, 560.0)),
            WindowMode::Git => Some((980.0, 680.0)),
        }
    }
}

/// git mode 的窗口里不可用的命令：窗口里只有 Git 视图（和查看差异的编辑区），文件树、搜索、
/// 侧栏开关、新建和打开文件、拆分、终端、运行都没有。这些命令的快捷键交给其他控件。
pub(crate) fn git_mode_hides(action: crate::keymap::Action) -> bool {
    use crate::keymap::Action::*;
    matches!(
        action,
        ToggleSidebar
            | ShowFiles
            | ShowOutline
            | QuickOpen
            | GoToSymbol
            | NewFile
            | OpenFile
            | AddFolder
            | SaveProjectAs
            | OpenProject
            | RemoteConnect
            | OpenRecentFile
            | FindInFiles
            | OpenSearchDialog
            | ReplaceInFiles
            | ReplaceAllInFiles
            | FindInFolder
            | SplitRight
            | SplitDown
            | MoveToSplitRight
            | MoveToSplitDown
            | MoveToNewWindow
            | OpenInTerminal
            | ToggleStatusBar
            | ToggleTerminal
            | ToggleTerminalPanel
            | ToggleOtherTerminalPanel
            | EnableTerminal
            | NewTerminal
            | NewEditorTerminal
            | RunConfiguration
            | RunCurrentFile
            | StopConfiguration
            | EditRunConfigurations
            | SelectPythonInterpreter
            | SendHttpRequest
    )
}

impl App {
    /// 窗口的模式。
    pub(crate) fn window_mode(&self) -> WindowMode {
        self.window.mode
    }

    /// 窗口是否在 note mode：为单独打开的文件或「Note Mode」开的、还没有打开目录。
    pub(crate) fn note_mode(&self) -> bool {
        self.window.mode == WindowMode::Note && self.editor.root().is_none()
    }

    /// 窗口是否在 git mode（不论是否已打开仓库）。
    pub(crate) fn git_mode(&self) -> bool {
        self.window.mode == WindowMode::Git
    }

    /// 让窗口进入 note mode（之后单独打开文件之前调用）。git mode 的窗口不变。
    pub(crate) fn enter_note_mode(&mut self) {
        if self.window.mode == WindowMode::Normal {
            self.window.mode = WindowMode::Note;
        }
    }

    /// 离开 note mode：打开了目录。git mode 不变。窗口换回普通窗口的大小（见
    /// [`Self::fit_normal_window`]）。
    pub(in crate::app) fn leave_note_mode(&mut self) {
        if self.window.mode == WindowMode::Note {
            self.window.mode = WindowMode::Normal;
            self.fit_normal_window(true);
        }
    }

    /// 窗口关闭（隐藏后重新显示时回到开始页）：回到 normal mode，下次显示时是普通窗口的大小。
    pub(in crate::app) fn leave_window_mode(&mut self) {
        if self.window.mode != WindowMode::Normal {
            self.window.mode = WindowMode::Normal;
            self.fit_normal_window(false);
        }
    }

    /// 回到 normal mode 的窗口换回记下的普通窗口的大小（note mode、git mode 的窗口是小窗口）；
    /// `maximize` 为真且记下的窗口是最大化的时同样最大化（隐藏着的窗口不最大化，免得被显示出来）。
    /// 全屏的窗口不动。
    pub(in crate::app) fn fit_normal_window(&mut self, maximize: bool) {
        let Some(frame) = self.saved_window_frame() else {
            return;
        };
        if self.is_fullscreen() {
            return;
        }
        if let Some(window) = &self.window.handle {
            let size = winit::dpi::LogicalSize::new(frame.width, frame.height);
            let _ = window.request_inner_size(size);
            if maximize && frame.maximized {
                window.set_maximized(true);
            }
        }
    }

    /// Git 视图是否占满窗口：git mode 的窗口打开了仓库，没有差异等标签。有标签时 Git 视图在
    /// 左边、编辑区在右边，和 normal mode 的侧栏一样。
    pub(crate) fn git_fills_window(&self) -> bool {
        self.git_mode() && self.editor.root().is_some() && self.editor.documents.is_empty()
    }

    /// 是否记下这个窗口的现场、最近列表和下次启动时恢复的目录：git mode 的窗口不记，它打开的
    /// 仓库按 normal mode 打开时的现场不受影响。
    pub(crate) fn keeps_session(&self) -> bool {
        self.window.mode != WindowMode::Git
    }

    /// 程序坞菜单的「Note Mode」：让这个新开的窗口进入 note mode，其中有一个未命名的标签（启动时
    /// 新建的未命名文件就用它），焦点在编辑区。
    pub(crate) fn start_note(&mut self) {
        self.enter_note_mode();
        if self.editor.documents.is_empty() {
            self.new_file();
        }
        self.focus = Focus::Editor;
        self.fit_mode_window();
        self.relayout();
        self.request_redraw();
    }

    /// 程序坞菜单的「Git Mode」：让这个新开的窗口进入 git mode，列出本机的全部仓库。启动时新建的
    /// 未命名文件不要。
    pub(crate) fn start_git(&mut self) {
        self.window.mode = WindowMode::Git;
        if let Some(index) = self.startup_file_index() {
            self.discard_tab(self.editor.documents[index].id);
        }
        self.fit_mode_window();
        self.open_git_home();
        self.relayout();
        self.request_redraw();
    }

    /// 把拿来用的已有窗口（空着的开始页、关着的窗口）改成这种模式的大小；全屏的窗口不动。
    ///
    /// 新建的窗口在创建时就是这个大小（见 `Opening::size`）。
    pub(in crate::app) fn fit_mode_window(&mut self) {
        let Some((width, height)) = self.window.mode.size() else {
            return;
        };
        if self.is_fullscreen() {
            return;
        }
        if let Some(window) = &self.window.handle {
            window.set_maximized(false);
            let _ = window.request_inner_size(winit::dpi::LogicalSize::new(width, height));
        }
    }

    /// 把这种模式的窗口放到所在显示器的正中。
    ///
    /// 拿来用的开始页在系统或上次记下的位置上，改小以后偏在一角；新建的窗口按来源窗口错开，不用
    /// 这个。
    pub(crate) fn center_window(&self) {
        let (Some((width, height)), Some(window)) = (self.window.mode.size(), &self.window.handle)
        else {
            return;
        };
        let Some(monitor) = window.current_monitor().filter(|_| !self.is_fullscreen()) else {
            return;
        };
        let (scale, at, size) = (monitor.scale_factor(), monitor.position(), monitor.size());
        let x = f64::from(at.x) + (f64::from(size.width) - width * scale) / 2.0;
        let y = f64::from(at.y) + (f64::from(size.height) - height * scale) / 2.0;
        window.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
    }
}
