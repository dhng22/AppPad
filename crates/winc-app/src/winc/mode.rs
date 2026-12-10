//! 新开窗口的请求：程序坞菜单的「新建窗口」「Note Mode」「Git Mode」，以及 `apppad://note`、
//! `apppad://git` 链接（Note、Git 应用）。

use super::*;

impl Winc {
    /// 程序坞菜单在别的应用位于前台时也能用，新建后还要把窗口切到前台。
    ///
    /// note mode、git mode（见 [`WindowMode`]）先用空着的、没有全屏的本机窗口（如由链接启动时的
    /// 开始页），没有时新建一个小窗口；note mode 的窗口里有一个未命名的标签，git mode 的窗口列出
    /// 本机的仓库。
    pub(super) fn open_new_window(&mut self, event_loop: &ActiveEventLoop, mode: WindowMode) {
        let blank = (self.blank_local_window())
            .filter(|_| mode != WindowMode::Normal)
            .filter(|key| self.windows.iter().any(|s| s.key == *key && !s.app.is_fullscreen()));
        let reused = blank.is_some();
        let blank = blank.or_else(|| self.new_window(event_loop, None, None, true, mode));
        let Some(key) = blank else {
            return;
        };
        self.activate(key);
        if let Some(app) = self.by_key(key) {
            match mode {
                WindowMode::Normal => {}
                WindowMode::Note => app.start_note(),
                WindowMode::Git => app.start_git(),
            }
            if reused {
                app.center_window();
            }
            app.raise();
        }
        self.refresh_shared();
    }

    /// 同 [`Self::blank_window`]，只要本机的窗口（不是 [`App::is_remote_window`]）。
    pub(super) fn blank_local_window(&self) -> Option<WindowKey> {
        let active = self.active_key();
        let blanks = (self.windows.iter())
            .filter(|slot| slot.app.is_blank() && !slot.app.is_remote_window());
        blanks
            .min_by_key(|slot| Some(slot.key) != active)
            .map(|slot| slot.key)
    }
}
