//! 新开窗口的请求：程序坞菜单的「新建窗口」「Note Mode」和 `apppad://note` 链接（如 Note 应用）。

use super::*;

impl Winc {
    /// 程序坞菜单在别的应用位于前台时也能用，新建后还要把窗口切到前台。
    ///
    /// `note` 为真时开 note mode 的窗口（见 `App::note_mode`），其中有一个未命名的标签：先用空着
    /// 的本机窗口（如由链接启动时的开始页），没有时新建。
    pub(super) fn open_new_window(&mut self, event_loop: &ActiveEventLoop, note: bool) {
        let blank = self.blank_local_window().filter(|_| note);
        let Some(key) = blank.or_else(|| self.new_window(event_loop, None, None, true)) else {
            return;
        };
        self.activate(key);
        if let Some(app) = self.by_key(key) {
            if note {
                app.start_note();
            }
            app.raise();
        }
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
