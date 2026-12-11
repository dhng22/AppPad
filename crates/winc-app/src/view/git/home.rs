//! git mode 的窗口里本机仓库的列表（见 `app::git::home`）：铺在编辑区一栏，上面是搜索框，下面
//! 每个仓库一行。它是窗口自己的内容，不画卡片，也不盖住顶栏。
//!
//! 一行的写法和位置选择器的行相同：名字后面是未提交的更改数，右端先是和上游差的提交数，最右是
//! 分支；放不下时截短的是分支名，其次是名字。选中的行是强调色实底，鼠标所在的行浅浅一层底色。

use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

use winc_i18n::t;

use super::track;
use crate::app::git::home::{GIT_HOME_ROW, GitHomeHit};
use crate::app::Focus;
use crate::view::*;

/// 行内的内容离行左右两边的距离（逻辑像素）。
const INSET: f32 = 12.0;
/// 名字和后面的更改数之间的距离（逻辑像素）。
const COUNT_GAP: f32 = 6.0;
/// 名字（连同更改数）右边到右端文字的最小距离（逻辑像素）。
const NAME_GAP: f32 = 12.0;
/// 分支名最多占一行宽度的比例：再长就截短，留给名字。
const HEAD_SHARE: f32 = 0.45;
/// 更改数徽标的高度（逻辑像素）。
const BADGE_H: f32 = 16.0;
/// 更改数徽标里数字离细框左右的距离（逻辑像素）。
const BADGE_PAD: f32 = 5.0;
/// 放大镜一列的中线离搜索框左边的距离（逻辑像素）。
const ICON_CENTER: f32 = 16.0;
/// 搜索框里的字离搜索框左边的距离（逻辑像素）。
const TEXT_LEFT: f32 = 30.0;

/// 绘制搜索框和各行，记下可以点的地方。
pub(in crate::view) fn draw(app: &mut App, frame: &mut Frame<'_>) {
    let parts = app.git_home_parts();
    if parts.list.w <= 0.0 {
        app.hits.git_home.clear();
        return;
    }
    draw_search(app, frame, parts.search);
    let mut hits = vec![(parts.search, GitHomeHit::Search)];
    draw_rows(app, frame, parts.list, &mut hits);
    app.hits.git_home = hits;
}

/// 绘制搜索框：左边是放大镜；还在查找、读取仓库时右端转着加载图标。
fn draw_search(app: &mut App, frame: &mut Frame<'_>, field: Rect) {
    let p = Arc::clone(&app.palette);
    let focused = app.focus == Focus::GitHome;
    field_box(app, frame, field, p.editor_bg, focused, false);
    let middle = field.y + field.h / 2.0;
    icons::magnifier(frame, (field.x + ICON_CENTER, middle), p.text_dim, field);
    let x = field.x + TEXT_LEFT;
    let mut right = field.right() - INSET;
    if app.git_home_loading() {
        icons::spinner(frame, (right - 6.0, middle), 5.0, icons::spin_turn(), p.text_dim, field);
        right -= 12.0 + 6.0;
    }
    let area = Rect::new(x, field.y, (right - x).max(0.0), field.h);
    let placeholder = t!("git-location-picker-placeholder");
    let mut input = std::mem::take(&mut app.git.machine.input);
    let caret = draw_bar_field(app, frame, area, &mut input, placeholder, focused);
    app.git.machine.input = input;
    if caret.is_some() {
        app.ime.cursor = caret;
    }
}

/// 绘制列表中露出来的各行；没有行时写明是还在找、没找到还是没有合乎查询的。
fn draw_rows(app: &App, frame: &mut Frame<'_>, list: Rect, hits: &mut Vec<(Rect, GitHomeHit)>) {
    let home = &app.git.machine;
    if home.rows.is_empty() {
        let text = if !home.repos.is_empty() {
            t!("git-location-picker-empty")
        } else if app.git_home_loading() {
            t!("git-home-scanning")
        } else {
            t!("git-home-empty")
        };
        let row = Rect::new(list.x, list.y, list.w, GIT_HOME_ROW.min(list.h));
        ui_text(frame, app, list.x + INSET, row, text, app.palette.text_dim, list);
        return;
    }
    let first = (home.scroll / GIT_HOME_ROW).floor().max(0.0) as usize;
    let end = ((home.scroll + list.h) / GIT_HOME_ROW).ceil().max(0.0) as usize;
    for i in first..end.min(home.rows.len()) {
        let y = list.y + i as f32 * GIT_HOME_ROW - home.scroll;
        let row = Rect::new(list.x, y, list.w, GIT_HOME_ROW);
        draw_row(app, frame, row, i, list);
        // 滚到一半的行只有露出来的部分可以点。
        let (top, bottom) = (row.y.max(list.y), row.bottom().min(list.bottom()));
        if bottom > top {
            hits.push((Rect::new(row.x, top, row.w, bottom - top), GitHomeHit::Row(i)));
        }
    }
}

/// 绘制第 `i` 行：名字和更改数在左，和上游差的提交数、分支在右。
fn draw_row(app: &App, frame: &mut Frame<'_>, row: Rect, i: usize, clip: Rect) {
    let p = &*app.palette;
    let home = &app.git.machine;
    let place = &home.rows[i];
    let selected = home.selected == i;
    let hovered = app.pointer.hover == Hover::GitHome(GitHomeHit::Row(i));
    let band = row.inset(0.0, 1.0);
    let (text, dim) = if selected {
        frame.rect_clipped(band, RADIUS_ROW, p.accent_fill, clip);
        (p.text_on_accent, p.text_on_accent)
    } else {
        if hovered {
            frame.rect_clipped(band, RADIUS_ROW, p.hover, clip);
        }
        (p.text, p.text_dim)
    };
    let state = app.place_state(&place.path);
    let small = app.fonts.ui_small;

    // 分支在最右端，前面是和上游差的提交数；放不下时截短的是分支名。
    let mut right = row.right() - INSET;
    let counts = track::counts(state.ahead, state.behind);
    let space = frame.measure(Font::ui(small), " ");
    let counted = match counts.is_empty() {
        true => 0.0,
        false => track::width(frame, small, &counts) + space,
    };
    let head = state.head.as_deref().unwrap_or_default();
    let room = (row.w * HEAD_SHARE - counted).max(0.0);
    let head = ellipsize(frame, head, small, room);
    right -= frame.measure(Font::ui(small), &head);
    ui_text_small(frame, app, right, row, &head, dim, clip);
    if !counts.is_empty() {
        if !head.is_empty() {
            right -= space;
        }
        right -= track::width(frame, small, &counts);
        track::draw(frame, app, (right, row), &counts, clip, |side| match selected {
            true => text,
            false => track::ink(p, side),
        });
    }

    // 名字，后面是未提交的更改数（强调色）。
    let x = row.x + INSET;
    let count = (state.changes > 0).then(|| state.changes.to_string());
    let counted = (count.as_deref()).map_or(0.0, |c| COUNT_GAP + badge_width(app, frame, c));
    let room = (right - NAME_GAP - counted - x).max(0.0);
    let name = ellipsize(frame, &place.label, app.fonts.ui, room);
    let width = frame.measure(Font::ui(app.fonts.ui), &name);
    ui_text(frame, app, x, row, &name, text, clip);
    if let Some(count) = count {
        let ink = if selected { text } else { change_ink(p) };
        draw_change_badge(app, frame, (x + width + COUNT_GAP, row), &count, ink, clip);
    }
}

/// 更改数的颜色：比强调色亮一些，在名字旁边一眼看得到。
pub(in crate::view) fn change_ink(p: &Palette) -> Color {
    let lift = if p.dark { 0.3 } else { 0.12 };
    p.accent.mix(Color::hex(0xffffff), lift)
}

/// 更改数徽标 `count` 的宽度（逻辑像素）。
pub(in crate::view) fn badge_width(app: &App, frame: &mut Frame<'_>, count: &str) -> f32 {
    (frame.measure(Font::ui(app.fonts.ui_small), count) + 2.0 * BADGE_PAD).round()
}

/// 在 `x` 处、行 `row` 的竖直正中画未提交的更改数 `count`：同色的细框圈着数字，裁剪到 `clip`。
/// git mode 的仓库列表和位置选择器的行都用它。
pub(in crate::view) fn draw_change_badge(
    app: &App,
    frame: &mut Frame<'_>,
    (x, row): (f32, Rect),
    count: &str,
    ink: Color,
    clip: Rect,
) {
    let h = BADGE_H.min(row.h);
    let top = row.y + ((row.h - h) / 2.0).round();
    let badge = Rect::new(x.round(), top, badge_width(app, frame, count), h);
    // 一像素宽的细框：两条横线连着两端的半圆，线的中心落在像素中间。
    let (x0, y0) = (badge.x + 0.5, badge.y + 0.5);
    let (w, h) = (badge.w - 1.0, badge.h - 1.0);
    let r = h / 2.0;
    let (left, right, middle) = (x0 + r, x0 + w - r, y0 + r);
    let outline = [
        Stroke::Line(left, y0, right, y0),
        Stroke::Line(left, y0 + h, right, y0 + h),
        Stroke::Arc(left, middle, r, FRAC_PI_2, 3.0 * FRAC_PI_2),
        Stroke::Arc(right, middle, r, -FRAC_PI_2, FRAC_PI_2),
    ];
    frame.stroke(&outline, 1.0, ink, clip);
    ui_text_small(frame, app, badge.x + BADGE_PAD, row, count, ink, clip);
}
