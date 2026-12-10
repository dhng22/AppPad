//! git mode 的仓库列表（见 `App::git_mode`）：本机的全部仓库。
//!
//! 窗口没有打开仓库时列表铺满窗口（[`GitAnchor::Home`]）；打开了仓库时提交视图的位置行展开的也是
//! 这份列表（[`GitAnchor::Location`]），选中一个就在这个窗口换成它。各行和位置选择器相同（见
//! [`Place`]）。
//!
//! 仓库在后台查找（[`git::scan_machine`]），找到一批列出一批；找完以后再逐个读出分支、和上游
//! 差的提交数和改动数。这个进程上次找到的仓库先列出来，之后开的 git mode 窗口不用从空列表等起。

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use winc_editor::git::{self, Status};
use winc_i18n::t;

use super::Cancel;
use super::location_picker::Place;
use crate::app::input::palette::{needle, rate};
use crate::app::{App, CloseRequest, Focus, GitAnchor, UserEvent};
use crate::layout::SidebarView;

/// 从用户目录往下查找的层数：`~/Documents/Code/组/仓库` 在第 4 层，再留两层。
const DEPTH: usize = 6;
/// 查找、读取期间两次刷新列表至少相隔的时间。
const WAKE: Duration = Duration::from_millis(150);
/// 读出的状态攒够这么多个就写入一次，列表上的分支一批批出现。
const BATCH: usize = 8;

/// 这个进程最近一次找完的本机仓库（查找的是用户目录时）。
static FOUND: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// 后台查找写入的结果；每次查找一份，换了查找以后旧的那份没人再读。
#[derive(Default)]
struct Scan {
    /// 这次已经找到的仓库。
    found: Vec<PathBuf>,
    /// 是否已经找完（之后在读各仓库的状态）。
    scanned: bool,
    /// 查找和读取是否都结束了（包括取消）。
    done: bool,
}

/// 仓库列表的状态。
#[derive(Default)]
pub(crate) struct GitHome {
    /// 列出的仓库，按名字排好。
    pub(crate) repos: Vec<PathBuf>,
    /// 各行名字相对的目录：全部仓库共同的上级目录；为 `None` 时名字从用户目录（`~`）写起。
    base: Option<PathBuf>,
    /// 这次查找写入的结果。
    scan: Arc<Mutex<Scan>>,
    /// 正在进行的查找和读取；都结束时为 `None`。
    running: Option<Cancel>,
    /// 列表关掉以后是否要重新铺满窗口（见 [`App::git_home_closed`]）。
    reopen: bool,
    /// 查找的起点；为空时是用户目录。测试中指定，不去查找真实的用户目录。
    pub(crate) roots: Vec<PathBuf>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 全部仓库共同的上级目录，各行的名字相对它来写；是用户目录或在它之上（或没有仓库）时为 `None`。
fn common_base(repos: &[PathBuf], home: Option<&Path>) -> Option<PathBuf> {
    let mut base = repos.first()?.parent()?.to_path_buf();
    for repo in &repos[1..] {
        while !repo.starts_with(&base) {
            base = base.parent()?.to_path_buf();
        }
    }
    // 只有一个仓库时也写出它的上级：名字至少是「上级/仓库」，看得出在哪里。
    if repos.len() == 1 {
        base = base.parent().map_or(base.clone(), Path::to_path_buf);
    }
    let above_home = home.is_some_and(|home| home.starts_with(&base));
    (!above_home).then_some(base)
}

/// 仓库 `repo` 在列表里的名字：相对 `base` 的路径；没有 `base` 时从用户目录写起。
fn label_of(base: Option<&Path>, repo: &Path, home: Option<&Path>) -> String {
    if let Some(inner) = base.and_then(|base| repo.strip_prefix(base).ok())
        && !inner.as_os_str().is_empty()
    {
        return inner.to_string_lossy().into_owned();
    }
    match home.and_then(|home| repo.strip_prefix(home).ok()) {
        Some(inner) => format!("~/{}", inner.to_string_lossy()),
        None => repo.to_string_lossy().into_owned(),
    }
}

impl App {
    /// 是否该铺满窗口列出本机的仓库：git mode 的窗口还没有打开仓库。
    pub(crate) fn git_home_wanted(&self) -> bool {
        self.git_mode() && self.editor.workspace.is_none() && !self.window.hidden
    }

    /// 本机仓库的列表是否正铺满窗口。
    pub(crate) fn git_home_shown(&self) -> bool {
        self.picker_lists_locations() && self.overlays.picker.anchor == GitAnchor::Home
    }

    /// 是否还在查找仓库或读取它们的状态：列表的搜索框右端转着加载图标。
    pub(crate) fn git_home_loading(&self) -> bool {
        self.git.machine.running.is_some()
    }

    /// 铺满窗口列出本机的仓库，同时在后台重新查找一次。
    pub(crate) fn open_git_home(&mut self) {
        self.open_places(true);
        self.overlays.picker.anchor = GitAnchor::Home;
        self.relayout();
    }

    /// 列表被关掉（Esc 以外，比如打开了命令面板又关掉）：还没有打开仓库时稍后重新铺满窗口。
    pub(in crate::app) fn git_home_closed(&mut self) {
        if !self.git_home_wanted() {
            return;
        }
        self.git.machine.reopen = true;
        if let Some(proxy) = &self.link.proxy {
            let _ = proxy.send_event(UserEvent::GitHome);
        }
    }

    /// 窗口关闭：停下查找。
    pub(in crate::app) fn close_git_home(&mut self) {
        if let Some(cancel) = self.git.machine.running.take() {
            cancel.cancel();
        }
        self.git.machine.reopen = false;
    }

    /// 列表铺满窗口时按 Esc：清掉查询，列表不关。
    pub(in crate::app) fn git_home_escape(&mut self) {
        if !self.overlays.picker.input.text().is_empty() {
            self.overlays.picker.input.set_text("");
            self.picker_refresh();
            self.relayout();
        }
        self.request_redraw();
    }

    /// 在后台重新查找本机的仓库，找完再逐个读出它们的状态；正在进行的查找先取消。
    pub(in crate::app) fn git_home_scan(&mut self) {
        if let Some(cancel) = self.git.machine.running.take() {
            cancel.cancel();
        }
        if self.git.machine.repos.is_empty() {
            let known = lock(&FOUND).clone();
            self.adopt_home_repositories(known);
        }
        let real = self.git.machine.roots.is_empty();
        let roots = match real {
            true => crate::app::workspace::picker::home_dir().into_iter().collect(),
            false => self.git.machine.roots.clone(),
        };
        let cancel = Cancel::default();
        self.git.machine.running = Some(cancel.clone());
        let scan = Arc::new(Mutex::new(Scan::default()));
        self.git.machine.scan = Arc::clone(&scan);
        let summaries = Arc::clone(&self.git.summaries);
        let version = Arc::clone(&self.git.summaries_version);
        let proxy = self.link.proxy.clone();
        let wake = move || {
            if let Some(proxy) = &proxy {
                let _ = proxy.send_event(UserEvent::GitHome);
            }
        };
        self.spawn_git(UserEvent::GitHome, move |tool| {
            let mut last = Instant::now();
            git::scan_machine(&roots, DEPTH, &cancel, |hits| {
                lock(&scan).found.extend(hits);
                if last.elapsed() >= WAKE {
                    wake();
                    last = Instant::now();
                }
            });
            let found = {
                let mut scan = lock(&scan);
                scan.scanned = !cancel.is_cancelled();
                scan.found.clone()
            };
            if real && !cancel.is_cancelled() {
                *lock(&FOUND) = found.clone();
            }
            wake();
            // 按列表的顺序读状态：上面几行先有分支。
            if let Ok(git) = tool {
                let home = crate::app::workspace::picker::home_dir();
                let base = common_base(&found, home.as_deref());
                let mut ordered = found;
                ordered.sort_by_cached_key(|p| {
                    label_of(base.as_deref(), p, home.as_deref()).to_lowercase()
                });
                let mut read: Vec<(PathBuf, Status)> = Vec::new();
                let flush = |read: &mut Vec<(PathBuf, Status)>| {
                    lock(&summaries).extend(read.drain(..));
                    version.fetch_add(1, Ordering::Release);
                };
                for path in ordered {
                    if cancel.is_cancelled() {
                        break;
                    }
                    if let Ok(status) = git.status(&path, &cancel) {
                        read.push((path, status));
                    }
                    if read.len() >= BATCH || last.elapsed() >= WAKE {
                        flush(&mut read);
                        wake();
                        last = Instant::now();
                    }
                }
                flush(&mut read);
            }
            lock(&scan).done = true;
        });
    }

    /// 收下后台查找、读取的进展（`UserEvent::GitHome`）：更新列表，结束时停下加载图标；列表被关
    /// 掉过时重新铺满窗口。
    pub(in crate::app) fn take_git_home(&mut self) {
        let (found, scanned, done) = {
            let scan = lock(&self.git.machine.scan);
            (scan.found.clone(), scan.scanned, scan.done)
        };
        // 找完之前只增不减：上次找到的仓库先留着，找完以后以这次的为准。
        let repos = match scanned {
            true => found,
            false => {
                let mut repos = self.git.machine.repos.clone();
                repos.extend(found);
                repos
            }
        };
        self.adopt_home_repositories(repos);
        if done {
            self.git.machine.running = None;
        }
        if std::mem::take(&mut self.git.machine.reopen)
            && self.git_home_wanted()
            && !self.overlays.picker.open
            && self.overlays.form_dialog.is_none()
        {
            self.open_git_home();
        }
        self.request_redraw();
    }

    /// 换上仓库列表 `repos`：去重、按名字排好；列表开着时重新排出各行，选中的仓库不变。
    fn adopt_home_repositories(&mut self, mut repos: Vec<PathBuf>) {
        repos.sort();
        repos.dedup();
        let home = crate::app::workspace::picker::home_dir();
        let base = common_base(&repos, home.as_deref());
        repos.sort_by_cached_key(|p| label_of(base.as_deref(), p, home.as_deref()).to_lowercase());
        if repos == self.git.machine.repos && base == self.git.machine.base {
            return;
        }
        self.git.machine.repos = repos;
        self.git.machine.base = base;
        if self.picker_lists_locations() && self.git_mode() {
            let rows = self.overlays.picker.location_rows.as_deref();
            let chosen = rows.and_then(|rows| rows.get(self.overlays.picker.selected));
            let chosen = chosen.map(|place| place.path.clone());
            self.location_picker_refresh();
            let rows = self.overlays.picker.location_rows.as_deref().unwrap_or_default();
            if let Some(at) = chosen.and_then(|path| rows.iter().position(|p| p.path == path)) {
                self.overlays.picker.selected = at;
            }
            self.relayout();
        }
    }

    /// 列表的各行：本机的仓库中名字或分支合乎查询的，当前打开的仓库打勾。
    pub(in crate::app) fn git_home_rows(&self) -> Vec<Place> {
        let query = needle(self.overlays.picker.input.text());
        let home = crate::app::workspace::picker::home_dir();
        let root = self.editor.root();
        let rows = self.git.machine.repos.iter().filter_map(|path| {
            let label = label_of(self.git.machine.base.as_deref(), path, home.as_deref());
            let head = self.place_state(path).head.unwrap_or_default();
            let hit = query.is_empty() || rate(&query, &format!("{label} {head}")).is_some();
            hit.then(|| Place {
                current: root == Some(path.as_path()),
                worktree: None,
                path: path.clone(),
                label,
                depth: 0,
                missing: false,
            })
        });
        rows.collect()
    }

    /// git mode 里打开目录 `path`（打开面板、拖进窗口、最近列表）：只打开仓库，`path` 在仓库里
    /// 时打开那个仓库；不在任何仓库里时说明，不打开。
    pub(in crate::app) fn git_open_folder(&mut self, path: &Path) {
        match git::find_root(path) {
            Some(repo) => self.git_open_repository(&repo),
            None => {
                let name = winc_editor::display_name(path);
                self.flash(t!("git-mode-not-repository", name = name));
            }
        }
    }

    /// git mode 里打开仓库 `repo`：窗口里换成它的 Git 视图。开着另一个仓库时先关掉它的差异标签
    /// （有未保存的修改时先询问）。
    pub(in crate::app) fn git_open_repository(&mut self, repo: &Path) {
        match self.editor.root().map(Path::to_path_buf) {
            Some(root) if winc_editor::same_folder(&root, repo) => self.show_git_view(),
            Some(_) => self.request_close(CloseRequest::Switch(repo.to_path_buf())),
            None => {
                if self.overlays.picker.open {
                    self.close_picker();
                }
                self.open_folder_now(repo);
            }
        }
    }

    /// git mode 里关掉仓库（「关闭目录」）：回到本机仓库的列表。
    pub(in crate::app) fn git_home_back(&mut self) {
        if self.editor.workspace.is_none() {
            return;
        }
        if !self.confirm_terminal_quit(CloseRequest::CloseFolder) {
            self.request_close(CloseRequest::CloseFolder);
        }
    }

    /// git mode 的窗口打开了仓库：侧栏换成 Git 视图并直接到位（没有展开、切换的动画），焦点放进
    /// 视图。
    pub(in crate::app) fn show_git_view(&mut self) {
        self.panels.sidebar.visible = true;
        self.panels.sidebar.motion = None;
        self.set_sidebar_view(SidebarView::Commit);
        self.panels.sidebar.view_slide = None;
        self.focus = match self.git.root {
            Some(_) => self.commit_view_focus(),
            None => Focus::Editor,
        };
        self.relayout();
        self.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_relative_to_the_common_folder() {
        let home = Path::new("/Users/me");
        let code = |p: &str| PathBuf::from(format!("/Users/me/Code/{p}"));
        let repos = [code("a/sol"), code("b/app"), code("tool")];
        let base = common_base(&repos, Some(home));
        assert_eq!(base.as_deref(), Some(Path::new("/Users/me/Code")));
        let names: Vec<String> = repos
            .iter()
            .map(|r| label_of(base.as_deref(), r, Some(home)))
            .collect();
        assert_eq!(names, ["a/sol", "b/app", "tool"]);

        // 只有一个仓库：写出它的上级。
        let one = [code("a/sol")];
        let base = common_base(&one, Some(home));
        assert_eq!(label_of(base.as_deref(), &one[0], Some(home)), "a/sol");

        // 分散在用户目录各处：从 `~` 写起。
        let spread = [code("sol"), PathBuf::from("/Users/me/dotfiles")];
        let base = common_base(&spread, Some(home));
        assert_eq!(base, None);
        assert_eq!(label_of(None, &spread[0], Some(home)), "~/Code/sol");
        assert!(common_base(&[], Some(home)).is_none());
    }
}
