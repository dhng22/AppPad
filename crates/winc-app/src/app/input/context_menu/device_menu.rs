//! macOS 上的设备菜单：打开期间后台还在列设备，列到的随到随补（见 [`App::scan_devices`]）。

use winit::window::Window;

use super::present::Prepared;
use super::*;

impl App {
    /// 弹出设备菜单（系统菜单），打开期间不时取走后台新列出的设备、换上新的各项，列完时去掉
    /// 「正在查找」；菜单关闭后才返回。
    pub(super) fn pop_up_device_menu(
        &mut self,
        window: &Window,
        items: &[Option<crate::macos::MenuItem<'_>>],
        place: crate::macos::MenuPlace,
        entries: &[MenuEntry],
        context: Context,
    ) {
        let loading = loading_tag(entries);
        let mut changed = false;
        let mut refresh = |replace: &mut crate::macos::ReplaceItems<'_>| {
            if !self.sync_scanned_devices() {
                return;
            }
            changed = true;
            let entries = self.run_device_entries();
            let prepared = self.prepare_menu(&entries, context, &mut 0);
            let items: Vec<_> = (prepared.iter())
                .map(|p| p.as_ref().map(Prepared::item))
                .collect();
            replace(&items, loading_tag(&entries));
            if let Some(menu) = self.overlays.context_menu.as_mut() {
                menu.entries = entries;
            }
        };
        crate::macos::popup_menu_live(window, items, place, loading, &mut refresh);
        // 菜单打开期间换了设备（标签栏上的设备名、等着设备的命令），关闭后重画。
        if changed {
            self.relayout();
            self.request_redraw();
        }
    }
}

/// 设备菜单中「正在查找」一行在系统菜单上的 `tag`（各项从 1 起依次编号，见 [`App::prepare_menu`]）；
/// 没有这一行时为 `None`。
fn loading_tag(entries: &[MenuEntry]) -> Option<isize> {
    let mut tag = 0;
    for entry in entries {
        if let MenuEntry::Item(command, _) | MenuEntry::Alternate(command, _) = entry {
            tag += 1;
            if *command == MenuCommand::RunDevicesLoading {
                return Some(tag);
            }
        }
    }
    None
}
