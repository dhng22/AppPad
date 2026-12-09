//! 终端标签栏上运行配置的一组按钮：配置名（下拉菜单）、运行（运行中是停止）、同步和选设备。

use super::*;

/// 配置名按钮最宽多少（逻辑像素），约容纳 8 个汉字；更长的名字截短。
const RUN_NAME_MAX: f32 = 104.0;

/// 配置名按钮中文字之外的宽度（逻辑像素）：左边距 8、下拉箭头及其边距 20。
pub(super) const RUN_NAME_CHROME: f32 = 28.0;

/// 设备按钮上设备名最宽多少（逻辑像素）；更长的名字截短。
const DEVICE_NAME_MAX: f32 = 120.0;

/// 设备按钮中文字之外的宽度（逻辑像素）：左边的图标及其边距 28、下拉箭头及其边距 20。
const DEVICE_CHROME: f32 = 48.0;

/// 设备按钮放不下名字时的宽度（逻辑像素）：只有图标和下拉箭头。
const DEVICE_COMPACT: f32 = 44.0;

/// 横向模式下运行的一组按钮和面板的按钮之间多留的宽度（逻辑像素），中间画分隔线。
pub(super) const RUN_GROUP_GAP: f32 = 9.0;

/// 留给标签和「+」的最小宽度（逻辑像素），约容纳两个标签；放不下配置名时只保留下拉箭头。
const RUN_TABS_MIN: f32 = 240.0;

/// 返回配置名按钮的宽度：`name` 是名字的宽度，`room` 是标签栏可用的总宽度，`title` 是至少留给
/// 标签的宽度，配置名后面还有运行按钮和宽 `tail` 的其他按钮（同步、选设备，含间隔）。
///
/// 面板窄时只保留下拉箭头，配置名可在菜单中看到；再窄时返回 `None`，用命令面板运行。
fn run_menu_space(name: f32, room: f32, title: f32, tail: f32) -> Option<f32> {
    let buttons = BUTTON + TAB_GAP + tail;
    // 向上取整：绘制时从按钮宽度减回文字宽度，浮点误差不能让放得下的名字被截短。
    let full = name.min(RUN_NAME_MAX).ceil() + RUN_NAME_CHROME;
    [full, BUTTON]
        .into_iter()
        .find(|menu| room - menu - buttons >= title)
}

/// 运行配置的按钮在标签栏上的位置。
pub(super) struct RunRects {
    /// 配置名和下拉箭头（只有一个运行按钮时与它重合）。
    pub(super) menu: Rect,
    /// 运行；有任务在运行时是停止。
    start: Rect,
    /// 同步：项目有可同步的内容时才有。
    sync: Option<Rect>,
    /// 选设备（设备的图标、名字和下拉箭头）：项目有应用模块时才有。
    device: Option<Rect>,
    /// 横向模式下与面板的按钮之间的分隔线的横坐标。
    divider: Option<f32>,
}

/// 运行配置的按钮在标签栏上的位置：配置名（下拉菜单）、运行（运行中是停止），其后是同步和选设备，
/// 像 IDE 的运行工具栏。
///
/// 还没有配置时只有运行按钮，点击后生成配置文件；没有打开目录、目录在远端主机上或太窄时没有按钮。
/// 竖向模式靠左排列，横向模式靠右排列；放不下时先省去设备名（只留图标和下拉箭头），再省去配置名
/// （只留下拉箭头），再省去选设备和同步。
pub(super) fn run_buttons(
    app: &App,
    frame: &mut Frame<'_>,
    left: f32,
    end: f32,
    y: f32,
) -> Option<RunRects> {
    app.editor
        .root()
        .filter(|root| !winc_backend::is_remote(root))?;
    let vertical = app.terminal_tab_list().is_some();
    let shown = app
        .terminal
        .strip
        .position
        .share(app.config.terminal_vertical_tabs == Some(true));
    let slot = BUTTON + TAB_GAP;
    let Some(config) = app.run.current() else {
        let last = Rect::new(end - BUTTON, y, BUTTON, BUTTON);
        let (title, button) = if vertical {
            (
                0.0,
                Rect::new(last.x + (left - last.x) * shown, y, BUTTON, BUTTON),
            )
        } else {
            (RUN_TABS_MIN, last)
        };
        return (end - left - BUTTON >= title).then_some(RunRects {
            menu: button,
            start: button,
            sync: None,
            device: None,
            divider: None,
        });
    };
    let font = Font::ui(app.fonts.ui);
    let name = frame.measure(font, &app.run.label(config));
    let sync_wanted = app.run.sync().is_some();
    let device_wanted = !app.run.platforms.is_empty();
    let device_name = frame.measure(font, &device_label(app));
    let device_full = DEVICE_CHROME + device_name.min(DEVICE_NAME_MAX).ceil();
    // 依次试：都完整；设备只留图标和箭头；配置名也只留箭头；省去选设备；省去同步。前两种要求配置名
    // 完整显示。
    let device_compact = device_wanted.then_some(DEVICE_COMPACT);
    let candidates = [
        (sync_wanted, device_wanted.then_some(device_full), true),
        (sync_wanted, device_compact, true),
        (sync_wanted, device_compact, false),
        (sync_wanted, None, false),
        (false, None, false),
    ];
    for (sync_kept, device_width, named) in candidates {
        let tail = if sync_kept { slot } else { 0.0 } + device_width.map_or(0.0, |w| w + TAB_GAP);
        let Some((menu, start)) = run_core(name, left, end, y, vertical, shown, tail) else {
            continue;
        };
        if named && !vertical && menu.w <= BUTTON + 0.5 {
            continue;
        }
        let mut x = start.right();
        let sync = sync_kept.then(|| {
            x += TAB_GAP;
            let rect = Rect::new(x, y, BUTTON, BUTTON);
            x += BUTTON;
            rect
        });
        let device = device_width.map(|width| {
            x += TAB_GAP;
            let rect = Rect::new(x, y, width, BUTTON);
            x += width;
            rect
        });
        debug_assert!(x <= start.right() + tail + 0.5);
        let divider = (!vertical).then_some(end + (TAB_GAP + RUN_GROUP_GAP) / 2.0);
        return Some(RunRects {
            menu,
            start,
            sync,
            device,
            divider,
        });
    }
    None
}

/// 设备按钮上的文字：选中的设备的名字；还没有设备时是「正在查找设备」或「选择设备」。
fn device_label(app: &App) -> String {
    match app.run.device() {
        Some(device) => device.name.clone(),
        None if app.run.scanning || !app.run.devices_listed => {
            t!("terminal-run-device-loading").to_owned()
        }
        None => t!("terminal-run-device-none").to_owned(),
    }
}

/// 有当前配置时配置名和运行按钮的位置；`name` 是配置名的宽度，`end` 是整组按钮的右端，运行按钮
/// 后面还有宽 `tail` 的其他按钮（含间隔）。
fn run_core(
    name: f32,
    left: f32,
    end: f32,
    y: f32,
    vertical: bool,
    shown: f32,
    tail: f32,
) -> Option<(Rect, Rect)> {
    if vertical {
        let full = run_menu_space(name, end - left, 0.0, tail)?;
        let top = run_menu_space(name, end - left, RUN_TABS_MIN, tail).unwrap_or(BUTTON);
        let width = top + (full - top) * shown;
        let menu = Rect::new(left, y, width, BUTTON);
        let start = Rect::new(menu.right() + TAB_GAP, y, BUTTON, BUTTON);
        let end_x = start.right() + tail;
        let shift = (end - end_x).max(0.0) * (1.0 - shown);
        let moved = |rect: Rect| Rect {
            x: rect.x + shift,
            ..rect
        };
        return Some((moved(menu), moved(start)));
    }
    let start = Rect::new(end - tail - BUTTON, y, BUTTON, BUTTON);
    let menu = run_menu_space(name, end - left, RUN_TABS_MIN, tail)?;
    let menu = Rect::new(start.x - TAB_GAP - menu, y, menu, BUTTON);
    Some((menu, start))
}

/// 绘制运行配置的按钮：配置名和下拉箭头，运行（有任务在运行时是停止），同步，选设备。有任务在运行时
/// 下拉菜单、同步和选设备变淡，不响应悬停。
pub(super) fn draw_run_buttons(
    app: &App,
    frame: &mut Frame<'_>,
    rects: RunRects,
    header: Rect,
    hits: &mut Vec<(Rect, HeaderHit)>,
) {
    let RunRects {
        menu,
        start,
        sync,
        device,
        divider,
    } = rects;
    use crate::app::MenuButton;
    use crate::app::terminal::run::RunButton;
    let p = &*app.palette;
    let hovered = |button| app.pointer.hover == Hover::TerminalHeader(HeaderHit::Run(button));
    let center = |rect: Rect| (rect.x + BUTTON / 2.0, rect.y + BUTTON / 2.0);
    let busy = app.run_config_running();
    let Some(config) = app.run.current() else {
        let on = hovered(RunButton::Start);
        draw_button(frame, p, start, header, on, false);
        if busy {
            icons::stop(frame, center(start), p.error, header);
        } else {
            let color = if on { p.text } else { p.text_muted };
            icons::play(frame, center(start), color, header);
        }
        hits.push((start, HeaderHit::Run(RunButton::Start)));
        return;
    };
    // 有任务在运行时不可用的按钮：底色不随悬停变化，图标和文字用淡色。
    let tool_color = |button, open: bool| {
        if busy {
            p.text_dim
        } else if open || hovered(button) {
            p.text
        } else {
            p.text_muted
        }
    };

    let open = app.overlays.menu_button == Some(MenuButton::RunConfigs);
    draw_button(
        frame,
        p,
        menu,
        header,
        !busy && hovered(RunButton::Menu),
        open,
    );
    let color = tool_color(RunButton::Menu, open);
    let arrow = if menu.w > BUTTON {
        let room = menu.w - RUN_NAME_CHROME;
        let label = app.run.label(config);
        let name = ellipsize(frame, &label, app.fonts.ui, room);
        ui_text(frame, app, menu.x + 8.0, menu, &name, color, menu);
        (menu.right() - 12.0, menu.y + menu.h / 2.0)
    } else {
        center(menu)
    };
    icons::chevron(frame, arrow, 8.0, icons::Direction::Down, color, menu);
    hits.push((menu, HeaderHit::Run(RunButton::Menu)));

    draw_button(frame, p, start, header, hovered(RunButton::Start), false);
    if busy {
        icons::stop(frame, center(start), p.error, header);
    } else {
        icons::play(frame, center(start), p.git_added, header);
    }
    hits.push((start, HeaderHit::Run(RunButton::Start)));

    if let Some(rect) = sync {
        draw_button(
            frame,
            p,
            rect,
            header,
            !busy && hovered(RunButton::Sync),
            false,
        );
        let color = tool_color(RunButton::Sync, false);
        icons::run_icon(frame, icons::Icon::Sync, center(rect), color, header);
        hits.push((rect, HeaderHit::Run(RunButton::Sync)));
    }
    // 选设备像配置名一样是下拉按钮：设备的图标、名字（放不下时省去）和下拉箭头。
    if let Some(rect) = device {
        let open = app.overlays.menu_button == Some(MenuButton::RunDevices);
        draw_button(
            frame,
            p,
            rect,
            header,
            !busy && hovered(RunButton::Device),
            open,
        );
        let color = tool_color(RunButton::Device, open);
        let icon = crate::app::terminal::run::device_icon(app.run.device());
        let mid = rect.y + rect.h / 2.0;
        icons::run_icon(frame, icon, (rect.x + 14.0, mid), color, header);
        if rect.w > DEVICE_COMPACT + 0.5 {
            let room = rect.w - DEVICE_CHROME;
            let label = device_label(app);
            let label = ellipsize(frame, &label, app.fonts.ui, room);
            ui_text(frame, app, rect.x + 28.0, rect, &label, color, rect);
        }
        let arrow = (rect.right() - 12.0, mid);
        icons::chevron(frame, arrow, 8.0, icons::Direction::Down, color, rect);
        hits.push((rect, HeaderHit::Run(RunButton::Device)));
    }
    if let Some(x) = divider {
        let line = Rect::new(x.round() - 0.5, start.y + 6.0, 1.0, BUTTON - 12.0);
        frame.rect_clipped(line, 0.0, p.separator, header);
    }
}
