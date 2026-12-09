//! Note mode：只是看、记几个文件的窗口，与开着目录的 normal mode 相对。
//!
//! 单独打开的文件（不在任何开着的目录里，见 `Winc::open_targets`）和程序坞菜单的「Note Mode」
//! 各开一个这样的窗口。窗口没有目录，因此没有文件树（见 [`App::has_file_tree`]）；关掉最后一个
//! 标签时窗口随之关闭，不回到开始页。在其中打开目录后转为 normal mode。

use super::*;

impl App {
    /// 窗口是否在 note mode：为单独打开的文件或「Note Mode」开的、还没有打开目录。
    pub(crate) fn note_mode(&self) -> bool {
        self.window.note && self.editor.root().is_none()
    }

    /// 让窗口进入 note mode（之后单独打开文件之前调用）。
    pub(crate) fn enter_note_mode(&mut self) {
        self.window.note = true;
    }

    /// 离开 note mode：打开了目录、窗口关闭（隐藏后重新显示时回到开始页）。
    pub(in crate::app) fn leave_note_mode(&mut self) {
        self.window.note = false;
    }

    /// 程序坞菜单的「Note Mode」：让这个新开的窗口进入 note mode，其中有一个未命名的标签（启动时
    /// 新建的未命名文件就用它），焦点在编辑区。
    pub(crate) fn start_note(&mut self) {
        self.enter_note_mode();
        if self.editor.documents.is_empty() {
            self.new_file();
        }
        self.focus = Focus::Editor;
        self.relayout();
        self.request_redraw();
    }
}
