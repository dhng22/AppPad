//! Gradle 项目中的应用模块：Android 应用、Compose 桌面应用、Kotlin/Wasm 或 Kotlin/JS 网页应用。
//!
//! 只读取 `settings.gradle(.kts)` 和各模块的构建文件，看其中的写法，不运行 Gradle。

use std::path::Path;

use super::{AppModule, Build, Platform};

/// 是否是 Gradle 项目：有 Gradle Wrapper 和设置文件。
pub(super) fn is_gradle_project(root: &Path) -> bool {
    root.join("gradlew").is_file() && settings(root).is_some()
}

fn settings(root: &Path) -> Option<String> {
    read(root, ["settings.gradle.kts", "settings.gradle"])
}

fn read(dir: &Path, names: [&str; 2]) -> Option<String> {
    names
        .into_iter()
        .find_map(|name| std::fs::read_to_string(dir.join(name)).ok())
}

/// 返回 `root` 中各个应用模块：设置文件包含的模块和根项目本身，按包含的顺序。一个模块可以同时
/// 是几个平台的应用（Compose Multiplatform 的 `composeApp`）。
pub(super) fn modules(root: &Path) -> Vec<AppModule> {
    if !root.join("gradlew").is_file() {
        return Vec::new();
    }
    let Some(settings) = settings(root) else {
        return Vec::new();
    };
    let mut paths = vec![String::new()];
    paths.extend(
        included(&settings)
            .into_iter()
            .map(|p| format!(":{}", p.trim_start_matches(':'))),
    );
    let mut found = Vec::new();
    for path in paths {
        let dir = path
            .trim_start_matches(':')
            .split(':')
            .fold(root.to_path_buf(), |dir, part| {
                if part.is_empty() { dir } else { dir.join(part) }
            });
        let Some(text) = read(&dir, ["build.gradle.kts", "build.gradle"]) else {
            continue;
        };
        let text = without_comments(&text);
        let module = |platform, build| AppModule {
            platform,
            path: if path.is_empty() {
                ":".to_owned()
            } else {
                path.clone()
            },
            build,
        };
        if applies_app_plugin(&text) {
            found.push(module(
                Platform::Android,
                Build::Gradle { web_target: None },
            ));
        }
        if is_desktop_app(&text) {
            found.push(module(
                Platform::Desktop,
                Build::Gradle { web_target: None },
            ));
        }
        if let Some(target) = web_target(&text) {
            found.push(module(
                Platform::Web,
                Build::Gradle {
                    web_target: Some(target),
                },
            ));
        }
    }
    found
}

/// 去掉行注释和块注释。
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("/*") {
        out.push_str(&rest[..at]);
        rest = rest[at..]
            .find("*/")
            .map_or("", |end| &rest[at + end + 2..]);
    }
    out.push_str(rest);
    let lines = out.lines().map(|line| match line.find("//") {
        // `https://` 之类在字符串中的不算注释。
        Some(at) if !line[..at].ends_with(':') => &line[..at],
        _ => line,
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// 构建文件是否应用了 Android 应用插件：直接写插件名，或经版本目录的别名、约定插件（如
/// `libs.plugins.android.application`、`libs.plugins.core.android.app`），或设置了 `applicationId`。
/// `apply false` 只是声明插件，不算。
pub(super) fn applies_app_plugin(text: &str) -> bool {
    const NAMES: &[&str] = &[
        "com.android.application",
        "android.application",
        "android-application",
        "androidApplication",
        "applicationId",
    ];
    let lines = text.lines().filter(|line| !line.contains("apply false"));
    lines.into_iter().any(|line| {
        let app = |(at, found): (usize, &str)| {
            let next = line[at + found.len()..].chars().next();
            !next.is_some_and(|c| c.is_ascii_alphabetic())
        };
        NAMES.iter().any(|name| line.contains(name)) || line.match_indices("android.app").any(app)
    })
}

/// 是否是 Compose 桌面应用：`compose.desktop { application { mainClass = … } }`。
fn is_desktop_app(text: &str) -> bool {
    text.contains("compose.desktop") && text.contains("application") && text.contains("mainClass")
}

/// 网页应用的 Kotlin 目标：`wasmJs` 或 `js` 目标在浏览器中运行（`browser`）并且输出可执行程序
/// （`binaries.executable()`）。
fn web_target(text: &str) -> Option<&'static str> {
    if !text.contains("browser") || !text.contains("binaries.executable()") {
        return None;
    }
    if text.contains("wasmJs") {
        return Some("wasmJs");
    }
    let js = text.match_indices("js").any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + 2..].trim_start().chars().next();
        !before.is_some_and(|c| c.is_alphanumeric() || c == '.' || c == '_')
            && matches!(after, Some('(' | '{'))
    });
    js.then_some("js")
}

/// 返回 `settings.gradle(.kts)` 中 `include` 的项目路径（如 `:app`），按出现的顺序。
///
/// 认 `include(":a", ":b")`（可以跨行）和 Groovy 的 `include ':a', ':b'`（行尾是逗号时接着读下一
/// 行）；`includeBuild` 不是。注释先去掉。
pub(super) fn included(text: &str) -> Vec<String> {
    let text = without_comments(text);
    let mut paths = Vec::new();
    let mut rest = text.as_str();
    while let Some(at) = rest.find("include") {
        let before = rest[..at].chars().next_back();
        let after = &rest[at + "include".len()..];
        rest = after;
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
            continue;
        }
        let trimmed = after.trim_start();
        let list = if let Some(inner) = trimmed.strip_prefix('(') {
            inner.split(')').next().unwrap_or_default().to_owned()
        } else if trimmed.starts_with(['"', '\'']) {
            let mut list = String::new();
            for line in trimmed.lines() {
                list.push_str(line);
                if !line.trim_end().ends_with(',') {
                    break;
                }
            }
            list
        } else {
            continue;
        };
        paths.extend(quoted(&list));
    }
    paths
}

/// 返回 `text` 中用单引号或双引号括起的各段文字。
fn quoted(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut chars = text.char_indices();
    while let Some((start, quote)) = chars.find(|&(_, c)| c == '"' || c == '\'') {
        let Some((end, _)) = chars.find(|&(_, c)| c == quote) else {
            break;
        };
        found.push(text[start + 1..end].to_owned());
    }
    found
}
