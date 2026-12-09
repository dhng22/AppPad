//! Xcode 中的 iOS 应用：项目根目录和下一层目录中的 `.xcodeproj` 和 `.xcworkspace`（如 Kotlin
//! Multiplatform 的 `iosApp/iosApp.xcodeproj`）。只在 macOS 上识别。

use std::path::Path;

use super::{AppModule, Build, Platform};

/// 不往里找的目录。
const SKIP: &[&str] = &[
    "build",
    "node_modules",
    "Pods",
    "DerivedData",
    ".git",
    ".gradle",
];

/// 返回 `root` 中构建 iOS 应用的 Xcode 项目；同一目录中有 CocoaPods 等生成的工作区时用工作区。
pub(super) fn modules(root: &Path) -> Vec<AppModule> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let mut dirs = vec![root.to_path_buf()];
    let children = std::fs::read_dir(root).into_iter().flatten().flatten();
    let mut children: Vec<_> = children
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .filter(|path| {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            !name.starts_with('.') && !SKIP.contains(&name) && !name.contains(".xc")
        })
        .collect();
    children.sort();
    dirs.extend(children);
    let mut found = Vec::new();
    for dir in dirs {
        let mut entries: Vec<_> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        entries.sort();
        let projects: Vec<_> = entries
            .iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "xcodeproj"))
            .filter(|path| builds_ios_app(path))
            .collect();
        let Some(project) = projects.first() else {
            continue;
        };
        let workspace = entries
            .iter()
            .find(|path| path.extension().is_some_and(|ext| ext == "xcworkspace"));
        let chosen = workspace.unwrap_or(project);
        let Ok(relative) = chosen.strip_prefix(root) else {
            continue;
        };
        found.push(AppModule {
            platform: Platform::Ios,
            path: relative.to_string_lossy().into_owned(),
            build: Build::Xcode,
        });
    }
    found
}

/// Xcode 项目中是否有 iOS 应用目标。
fn builds_ios_app(project: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(project.join("project.pbxproj")) else {
        return false;
    };
    text.contains("com.apple.product-type.application") && text.contains("iphoneos")
}
