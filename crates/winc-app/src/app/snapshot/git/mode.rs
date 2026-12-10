//! git mode 的测试（见 `App::git_mode`）：铺满窗口的本机仓库列表、打开仓库后只有 Git 视图、只打开
//! 仓库，以及这种窗口不记现场。

use super::*;
use crate::app::git::home::GitHomeHit;

/// 在 `dir` 下建仓库 `alpha`（有一个未提交的新文件）、`group/beta` 和一个不是仓库的 `plain`，
/// 返回 git mode 的窗口（只在 `dir` 里查找仓库）和这两个仓库；git 不可用时返回 `None`。
fn git_mode_app(name: &str) -> Option<(App, PathBuf, PathBuf, PathBuf)> {
    let dir = winc_config::files::canonicalize(search_folder(name)).unwrap();
    let (alpha, beta) = (dir.join("alpha"), dir.join("group/beta"));
    for repo in [&alpha, &beta] {
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/main.rs"), "fn main() {}\n").unwrap();
        if !make_repo(repo) {
            return None;
        }
    }
    std::fs::write(alpha.join("new.txt"), "new\n").unwrap();
    std::fs::create_dir_all(dir.join("plain/src")).unwrap();
    let mut app = blank_app(false);
    app.git.machine.roots = vec![dir.clone()];
    app.start_git();
    if git_unusable(&app) {
        return None;
    }
    Some((app, dir, alpha, beta))
}

fn labels(app: &App) -> Vec<String> {
    (app.git.machine.rows.iter()).map(|place| place.label.clone()).collect()
}

/// 位置选择器（浮层）列出的各行的名字。
fn picker_labels(app: &App) -> Vec<String> {
    let rows = app.overlays.picker.location_rows.as_deref().unwrap_or_default();
    rows.iter().map(|place| place.label.clone()).collect()
}

/// 本帧记下的第 `row` 行的中点。
fn row_center(app: &App, row: usize) -> (f32, f32) {
    let hit = app.hits.git_home.iter().find(|(_, hit)| *hit == GitHomeHit::Row(row));
    let rect = hit.expect("这一行没有画出来").0;
    (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
}

#[test]
fn git_mode_lists_the_repositories_and_opens_one_with_only_the_git_view() {
    let Some((mut app, dir, alpha, beta)) = git_mode_app("git-mode-home") else {
        return;
    };
    // 列表是窗口自己的内容，不是浮层：名字相对共同的上级目录，查找、读取都已结束，焦点在搜索框。
    assert!(app.git_mode() && app.git_home_shown());
    assert!(!app.overlays.picker.open);
    assert_eq!(app.focus, Focus::GitHome);
    assert!(!app.git_home_loading());
    assert_eq!(labels(&app), ["alpha", "group/beta"]);
    // 测试仓库本身带着的更改数（模板而定）再加上 alpha 里的新文件。
    let own = app.place_state(&beta).changes;
    assert_eq!(app.place_state(&alpha).changes, own + 1);
    assert_eq!(app.place_state(&alpha).head.as_deref(), Some("main"));
    assert!(!app.status_bar_shown() && !app.is_blank());
    shoot(&mut app, "git-mode-home");

    // 在搜索框里输入：只留下合乎的仓库；Esc 清掉查询。
    app.edit_field(|field| {
        field.set_text("bet");
        true
    });
    assert_eq!(labels(&app), ["group/beta"]);
    app.git_home_escape();
    assert!(app.git_home_shown());
    assert_eq!(labels(&app), ["alpha", "group/beta"]);
    // 上下键移动选中的行，停在两端。
    app.git_home_move(1);
    assert_eq!(app.git.machine.selected, 1);
    app.git_home_move(-5);
    assert_eq!(app.git.machine.selected, 0);
    // 行数很少，滚不动。
    app.scroll_git_home(200.0);
    assert_eq!(app.git.machine.scroll, 0.0);

    // 点 alpha 一行：窗口里只有它的 Git 视图，占满窗口；没有文件树、侧栏开关和状态栏。
    paint(&mut app);
    let (x, y) = row_center(&app, 0);
    app.on_mouse_move(x, y);
    assert_eq!(app.pointer.hover, Hover::GitHome(GitHomeHit::Row(0)));
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_up(MouseButton::Left);
    assert_eq!(app.editor.root(), Some(alpha.as_path()));
    assert!(!app.git_home_shown());
    assert_eq!(app.panels.sidebar.view, crate::layout::SidebarView::Commit);
    assert!(app.git_fills_window() && !app.has_file_tree() && !app.sidebar_button_shown());
    assert_eq!(app.layout.editor.w, 0.0);
    let window = app.layout.window;
    assert!(app.layout.sidebar.w > window.w - 2.0 * crate::theme::ISLAND_MARGIN - 1.0);
    for action in [Action::ToggleSidebar, Action::ShowFiles, Action::ToggleTerminal, Action::NewFile] {
        assert!(!app.action_available(action), "{action:?}");
    }
    assert!(app.action_available(Action::ShowCommit));
    // 不进最近列表，不记现场，也不是下次启动时恢复的目录。
    assert!(app.state.session_for(&alpha).is_none());
    assert_ne!(app.state.last.as_deref(), Some(alpha.as_path()));
    shoot(&mut app, "git-mode-repository");

    // 打开一个更改的差异：Git 视图让到左边，右边是差异；关掉差异后又占满窗口。
    let change = alpha.join("new.txt");
    app.open_path(&change);
    assert!(!app.git_fills_window() && app.layout.editor.w > 0.0);
    assert!(app.layout.sidebar.right() <= app.layout.editor.x);
    assert_eq!(app.tabs.new_tab, Rect::default());
    shoot(&mut app, "git-mode-file");
    app.run_action(Action::CloseTab);
    assert!(app.git_fills_window());
    // 没有标签时 ⌘W 关掉窗口（测试中只记下请求）。
    assert!(app.action_available(Action::CloseTab) || app.editor.active.is_none());

    // 只打开仓库：不在仓库里的目录不打开；仓库里的目录打开那个仓库。
    app.open_folder(&dir.join("plain/src"));
    assert_eq!(app.editor.root(), Some(alpha.as_path()));
    assert!(app.notices.take_text().is_some_and(|t| t.contains("src")));
    app.open_folder(&beta.join("src"));
    assert_eq!(app.editor.root(), Some(beta.as_path()));
    assert!(app.git_fills_window());

    // 关掉仓库：回到本机仓库的列表，焦点回到搜索框。
    app.run_action(Action::CloseFolder);
    assert!(app.editor.workspace.is_none() && app.git_home_shown());
    assert_eq!(app.focus, Focus::GitHome);
    assert_eq!(labels(&app), ["alpha", "group/beta"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 打开了仓库以后，位置行展开的也是本机仓库的列表，选中另一个就在这个窗口换成它。
#[test]
fn the_location_row_of_a_git_window_switches_between_the_repositories() {
    let Some((mut app, dir, alpha, beta)) = git_mode_app("git-mode-switch") else {
        return;
    };
    app.git_open_repository(&alpha);
    assert!(app.commit_parts().location.is_some());
    app.switch_location(true);
    assert!(app.picker_lists_repositories() && !app.git_home_shown());
    assert_eq!(picker_labels(&app), ["alpha", "group/beta"]);
    let rows = app.overlays.picker.location_rows.as_deref().unwrap();
    assert!(rows[0].current && !rows[1].current);
    shoot(&mut app, "git-mode-location-picker");
    app.overlays.picker.selected = 1;
    app.location_picker_accept();
    assert_eq!(app.editor.root(), Some(beta.as_path()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 窗口没有系统标题栏：git mode 的窗口和别的窗口一样，按住顶栏的空白处拖动窗口。仓库列表是窗口的
/// 内容，不是浮层：点在它外面什么都不关，打开目录等命令照常可用。
#[test]
fn a_git_window_moves_by_its_top_bar() {
    let Some((mut app, dir, alpha, _)) = git_mode_app("git-mode-drag") else {
        return;
    };
    let x = app.layout.window.w / 2.0;
    let top = crate::theme::ISLAND_MARGIN + 6.0;
    app.edit_field(|field| {
        field.set_text("al");
        true
    });
    paint(&mut app);
    assert!(app.over_title_bar(x, top));
    app.on_mouse_move(x, top);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_up(MouseButton::Left);
    assert!(app.pointer.title_click.is_some(), "按下顶栏没有交给窗口拖动");
    assert!(app.git_home_shown());
    assert_eq!(app.git.machine.input.text(), "al");
    // 列表下面的空白处：什么都不做，列表和查询都在。
    let below = app.layout.window.h - 40.0;
    app.on_mouse_move(x, below);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_up(MouseButton::Left);
    assert!(app.git_home_shown() && !app.overlays.picker.open);
    assert_eq!(app.git.machine.input.text(), "al");
    assert!(app.action_available(Action::OpenFolder));

    // 打开仓库后 Git 视图铺满窗口，它上面的一条同样拖动窗口。
    app.git_open_repository(&alpha);
    paint(&mut app);
    app.pointer.title_click = None;
    assert!(app.over_title_bar(x, top));
    app.on_mouse_move(x, top);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_up(MouseButton::Left);
    assert!(app.pointer.title_click.is_some(), "Git 视图上方的一条没有交给窗口拖动");
    let _ = std::fs::remove_dir_all(&dir);
}
