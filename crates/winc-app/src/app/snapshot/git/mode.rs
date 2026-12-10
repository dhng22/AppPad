//! git mode 的测试（见 `App::git_mode`）：铺满窗口的本机仓库列表、打开仓库后只有 Git 视图、只打开
//! 仓库，以及这种窗口不记现场。

use super::*;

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
    let rows = app.overlays.picker.location_rows.as_deref().unwrap_or_default();
    rows.iter().map(|place| place.label.clone()).collect()
}

#[test]
fn git_mode_lists_the_repositories_and_opens_one_with_only_the_git_view() {
    let Some((mut app, dir, alpha, beta)) = git_mode_app("git-mode-home") else {
        return;
    };
    // 铺满窗口的列表：名字相对共同的上级目录，查找、读取都已结束。
    assert!(app.git_mode() && app.git_home_shown());
    assert!(!app.git_home_loading());
    assert_eq!(labels(&app), ["alpha", "group/beta"]);
    // 测试仓库本身带着的更改数（模板而定）再加上 alpha 里的新文件。
    let own = app.place_state(&beta).changes;
    assert_eq!(app.place_state(&alpha).changes, own + 1);
    assert_eq!(app.place_state(&alpha).head.as_deref(), Some("main"));
    assert!(!app.status_bar_shown() && !app.is_blank());
    shoot(&mut app, "git-mode-home");

    // 查询只留下合乎的仓库；Esc 清掉查询，列表不关。
    app.overlays.picker.input.set_text("bet");
    app.picker_refresh();
    assert_eq!(labels(&app), ["group/beta"]);
    app.git_home_escape();
    assert!(app.git_home_shown());
    assert_eq!(labels(&app), ["alpha", "group/beta"]);

    // 选中 alpha：窗口里只有它的 Git 视图，占满窗口；没有文件树、侧栏开关和状态栏。
    app.overlays.picker.selected = 0;
    app.location_picker_accept();
    assert_eq!(app.editor.root(), Some(alpha.as_path()));
    assert!(!app.overlays.picker.open);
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

    // 关掉仓库：回到本机仓库的列表。
    app.run_action(Action::CloseFolder);
    assert!(app.editor.workspace.is_none() && app.git_home_shown());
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
    assert_eq!(labels(&app), ["alpha", "group/beta"]);
    let rows = app.overlays.picker.location_rows.as_deref().unwrap();
    assert!(rows[0].current && !rows[1].current);
    shoot(&mut app, "git-mode-location-picker");
    app.overlays.picker.selected = 1;
    app.location_picker_accept();
    assert_eq!(app.editor.root(), Some(beta.as_path()));
    let _ = std::fs::remove_dir_all(&dir);
}
