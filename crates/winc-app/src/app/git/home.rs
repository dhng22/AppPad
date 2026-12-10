//! git mode 的仓库列表（见 `App::git_mode`）：本机的全部仓库。
//!
//! 窗口没有打开仓库时，编辑区一栏就是这份列表：上面一个搜索框，下面每个仓库一行（见
//! `view::git::home`）。它是窗口自己的内容，不是浮层：顶栏照常拖动窗口，菜单、打开目录等命令照常
//! 可用。打开了仓库以后，提交视图的位置行展开的位置选择器列出的也是这些仓库（见
//! [`App::git_home_rows`]），选中一个就在这个窗口换成它。各行的写法和位置选择器相同（见 [`Place`]）。
//!
//! 仓库在后台查找（[`git::scan_machine`]），找到一批列出一批；找完以后再逐个读出分支、和上游
//! 差的提交数和改动数。这个进程上次找到的仓库先列出来，之后开的 git mode 窗口不用从空列表等起。

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cpui_render::Rect;
use winc_editor::git::{self, Status};
use winc_i18n::t;
use winit::event::KeyEvent;
use winit::keyboard::{Key, NamedKey};

use super::Cancel;
use super::location_picker::Place;
use crate::app::input::palette::{needle, rate};
use crate::app::{App, CloseRequest, Focus, UserEvent};
use crate::field::TextField;
use crate::layout::SidebarView;

/// 从用户目录往下查找的层数：`~/Documents/Code/组/仓库` 在第 4 层，再留两层。
const DEPTH: usize = 6;
/// 查找、读取期间两次刷新列表至少相隔的时间。
const WAKE: Duration = Duration::from_millis(150);
/// 读出的状态攒够这么多个就写入一次，列表上的分支一批批出现。
const BATCH: usize = 8;
/// 列表一栏的最大宽度（逻辑像素）：窗口再宽，一行的名字和分支也不隔得太远。
const WIDTH: f32 = 760.0;
/// 一行的高度（逻辑像素）。
pub(crate) const GIT_HOME_ROW: f32 = 28.0;
/// 搜索框的高度（逻辑像素）。
const SEARCH: f32 = 30.0;
/// 一栏离编辑区四边的距离（逻辑像素）。
const PAD: f32 = 16.0;
/// 搜索框和列表之间的距离（逻辑像素）。
const GAP: f32 = 10.0;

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
    /// 找到的全部仓库，按名字排好。
    pub(crate) repos: Vec<PathBuf>,
    /// 各行名字相对的目录：全部仓库共同的上级目录；为 `None` 时名字从用户目录（`~`）写起。
    base: Option<PathBuf>,
    /// 这次查找写入的结果。
    scan: Arc<Mutex<Scan>>,
    /// 正在进行的查找和读取；都结束时为 `None`。
    running: Option<Cancel>,
    /// 查找的起点；为空时是用户目录。测试中指定，不去查找真实的用户目录。
    pub(crate) roots: Vec<PathBuf>,
    /// 列表上方搜索框里的查询（焦点为 [`Focus::GitHome`] 时编辑它）。
    pub(crate) input: TextField,
    /// 列出的各行：`repos` 中合乎查询的，顺序相同。
    pub(crate) rows: Vec<Place>,
    /// 选中的行（`rows` 的下标）：方向键移动，回车打开。
    pub(crate) selected: usize,
    /// 列表往下滚动的距离（逻辑像素）。
    pub(crate) scroll: f32,
}

/// 仓库列表上可以点的地方，绘制时记下（见 `Hits::git_home`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitHomeHit {
    /// 搜索框。
    Search,
    /// 第几行（`GitHome::rows` 的下标）。
    Row(usize),
}

/// 仓库列表各部分的位置（逻辑像素），见 [`App::git_home_parts`]。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct GitHomeParts {
    /// 搜索框。
    pub(crate) search: Rect,
    /// 各行所在的区域，放不下的行滚动。
    pub(crate) list: Rect,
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
    /// 本机仓库的列表是否铺在窗口里：git mode 的窗口还没有打开仓库。
    pub(crate) fn git_home_shown(&self) -> bool {
        self.git_mode() && self.editor.workspace.is_none() && !self.window.hidden
    }

    /// 是否还在查找仓库或读取它们的状态：搜索框右端转着加载图标。
    pub(crate) fn git_home_loading(&self) -> bool {
        self.git.machine.running.is_some()
    }

    /// 列表各部分的位置：占编辑区一栏（顶栏以下），宽度有上限、居中；搜索框在上，各行在下。
    pub(crate) fn git_home_parts(&self) -> GitHomeParts {
        let area = self.layout.editor;
        let w = (area.w - 2.0 * PAD).clamp(0.0, WIDTH);
        let x = (area.x + (area.w - w) / 2.0).round();
        let search = Rect::new(x, area.y + PAD, w, SEARCH);
        let top = search.bottom() + GAP;
        let list = Rect::new(x, top, w, (area.bottom() - PAD - top).max(0.0));
        GitHomeParts { search, list }
    }

    /// 在窗口里列出本机的仓库（git mode 的窗口打开时、关掉仓库后），焦点放进搜索框，同时在后台
    /// 重新查找一次。
    pub(crate) fn open_git_home(&mut self) {
        if self.overlays.picker.open {
            self.close_picker();
        }
        self.focus = Focus::GitHome;
        self.git_home_scan();
        self.git_home_refresh();
        self.relayout();
        self.reset_blink();
        self.request_redraw();
    }

    /// 窗口关闭：停下查找。
    pub(in crate::app) fn close_git_home(&mut self) {
        if let Some(cancel) = self.git.machine.running.take() {
            cancel.cancel();
        }
    }

    /// 按查询重新排出各行：选中的仓库还列着时仍选中它，否则选中第一行。
    pub(in crate::app) fn git_home_refresh(&mut self) {
        let home = &self.git.machine;
        let chosen = home.rows.get(home.selected).map(|place| place.path.clone());
        let rows = self.git_home_rows(self.git.machine.input.text());
        let at = chosen.and_then(|path| rows.iter().position(|place| place.path == path));
        self.git.machine.selected = at.unwrap_or(0);
        self.git.machine.rows = rows;
        self.git_home_clamp_scroll();
        self.request_redraw();
    }

    /// 搜索框里的查询变了：从第一行列起。
    pub(in crate::app) fn git_home_query_changed(&mut self) {
        self.git.machine.rows.clear();
        self.git.machine.scroll = 0.0;
        self.git_home_refresh();
    }

    /// 按 Esc：清掉查询。
    pub(in crate::app) fn git_home_escape(&mut self) {
        if !self.git.machine.input.text().is_empty() {
            self.git.machine.input.set_text("");
            self.git_home_query_changed();
        }
        self.request_redraw();
    }

    /// 搜索框有焦点时的按键：上下键（及 `⌃N`/`⌃P`、翻页键）移动选中的行，回车打开它，Esc 清掉
    /// 查询，其余的编辑查询。
    pub(in crate::app) fn on_key_git_home(&mut self, event: &KeyEvent, base: &str, cmd: bool) {
        let ctrl = cfg!(target_os = "macos") && self.pointer.modifiers.control_key();
        let page = self.git_home_page();
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => self.git_home_escape(),
            Key::Named(NamedKey::Enter) => self.git_home_accept(),
            Key::Named(NamedKey::ArrowDown) => self.git_home_move(1),
            Key::Named(NamedKey::ArrowUp) => self.git_home_move(-1),
            Key::Named(NamedKey::PageDown) => self.git_home_move(page),
            Key::Named(NamedKey::PageUp) => self.git_home_move(-page),
            Key::Character(c) if ctrl && c.as_str() == "n" => self.git_home_move(1),
            Key::Character(c) if ctrl && c.as_str() == "p" => self.git_home_move(-1),
            _ => self.on_key_field(event, base, cmd),
        }
    }

    /// 选中的行往下（`by` 为正）或往上移，停在两端，并滚到能看见它。
    pub(in crate::app) fn git_home_move(&mut self, by: isize) {
        let count = self.git.machine.rows.len() as isize;
        if count == 0 {
            return;
        }
        let at = (self.git.machine.selected as isize + by).clamp(0, count - 1);
        self.git.machine.selected = at as usize;
        self.git_home_reveal_selected();
        self.request_redraw();
    }

    /// 列表一屏放得下的行数（至少一行）：翻页键移动的行数。
    fn git_home_page(&self) -> isize {
        (self.git_home_parts().list.h / GIT_HOME_ROW).floor().max(1.0) as isize
    }

    /// 滚动列表，让选中的行整行露出来。
    fn git_home_reveal_selected(&mut self) {
        let list = self.git_home_parts().list;
        let top = self.git.machine.selected as f32 * GIT_HOME_ROW;
        let scroll = &mut self.git.machine.scroll;
        if top < *scroll {
            *scroll = top;
        } else if top + GIT_HOME_ROW > *scroll + list.h {
            *scroll = top + GIT_HOME_ROW - list.h;
        }
        self.git_home_clamp_scroll();
    }

    /// 把滚动距离限制在列表的范围里：最后一行的下沿不离开列表的下沿。
    fn git_home_clamp_scroll(&mut self) {
        let list = self.git_home_parts().list;
        let content = self.git.machine.rows.len() as f32 * GIT_HOME_ROW;
        let most = (content - list.h).max(0.0);
        self.git.machine.scroll = self.git.machine.scroll.clamp(0.0, most);
    }

    /// 滚轮、触控板在列表上滚动 `dy`（逻辑像素，正数往下）。
    pub(in crate::app) fn scroll_git_home(&mut self, dy: f32) {
        self.git.machine.scroll += dy;
        self.git_home_clamp_scroll();
        self.refresh_pointer_hover();
        self.request_redraw();
    }

    /// 列表上的点击：搜索框里放置光标，点一行打开那个仓库。
    pub(in crate::app) fn click_git_home(&mut self, hit: GitHomeHit, x: f32, y: f32) {
        self.focus = Focus::GitHome;
        match hit {
            GitHomeHit::Search => self.click_field(x, y),
            GitHomeHit::Row(row) => {
                self.git.machine.selected = row;
                self.git_home_accept();
            }
        }
        self.reset_blink();
        self.request_redraw();
    }

    /// 打开选中的那一行的仓库。
    pub(in crate::app) fn git_home_accept(&mut self) {
        let home = &self.git.machine;
        let Some(path) = home.rows.get(home.selected).map(|place| place.path.clone()) else {
            return;
        };
        self.git_open_repository(&path);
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

    /// 收下后台查找、读取的进展（`UserEvent::GitHome`）：更新列表，结束时停下加载图标。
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
        self.request_redraw();
    }

    /// 换上仓库列表 `repos`：去重、按名字排好；重新排出列表的各行（位置选择器开着时也是），选中的
    /// 仓库不变。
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
        self.git_home_refresh();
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

    /// 本机的仓库中名字或分支合乎查询 `query` 的各行，当前打开的仓库打勾：铺在窗口里的列表用它
    /// 自己搜索框里的查询，位置选择器用选择器的。
    pub(in crate::app) fn git_home_rows(&self, query: &str) -> Vec<Place> {
        let query = needle(query);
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
