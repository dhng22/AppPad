//! `package.json` 中的网页应用和桌面应用（Tauri、Electron）：项目根目录和下一层目录中的。
//!
//! 网页应用要有开发服务器的脚本（`dev`，或 Create React App、Angular 的 `start`）并且用了常见的
//! 网页框架；脚本名来自项目文件，只认这里列出的固定名字。

use std::path::Path;

use super::{AppModule, Build, Platform};
use crate::json::Json;

/// 用了这些包的项目是网页应用。
const WEB_PACKAGES: &[&str] = &[
    "vite",
    "next",
    "nuxt",
    "astro",
    "@sveltejs/kit",
    "react-scripts",
    "@angular/cli",
    "webpack-dev-server",
    "parcel",
    "@remix-run/dev",
    "gatsby",
    "@vue/cli-service",
];

/// 不往里找的目录。
const SKIP: &[&str] = &["node_modules", "build", "dist", ".git", ".gradle", "Pods"];

/// 返回 `root` 和它下一层目录中的网页应用和桌面应用。
pub(super) fn modules(root: &Path) -> Vec<AppModule> {
    let mut dirs = vec![(root.to_path_buf(), ".".to_owned())];
    let children = std::fs::read_dir(root).into_iter().flatten().flatten();
    let mut children: Vec<_> = children
        .map(|entry| entry.path())
        .filter(|path| path.join("package.json").is_file())
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?.to_owned();
            (!name.starts_with('.') && !SKIP.contains(&name.as_str())).then_some((path, name))
        })
        .collect();
    children.sort();
    dirs.extend(children);
    let mut found = Vec::new();
    for (dir, path) in dirs {
        let Some(json) = std::fs::read_to_string(dir.join("package.json"))
            .ok()
            .and_then(|text| Json::parse(&text))
        else {
            continue;
        };
        let scripts: Vec<&str> = (json.get("scripts").and_then(Json::as_object))
            .map(|scripts| scripts.keys().map(String::as_str).collect())
            .unwrap_or_default();
        let has = |name: &str| scripts.contains(&name);
        let uses = |package: &str| {
            ["dependencies", "devDependencies"]
                .iter()
                .any(|key| json.get(key).and_then(|deps| deps.get(package)).is_some())
        };
        let manager = manager(&dir);
        let module = |platform, run: &str, build: Option<&str>| AppModule {
            platform,
            path: path.clone(),
            build: Build::Node {
                manager,
                run: run.to_owned(),
                build: build.map(str::to_owned),
            },
        };
        if uses("@tauri-apps/cli") && has("tauri") {
            found.push(module(Platform::Desktop, "tauri dev", Some("tauri build")));
        } else if uses("electron") && has("start") {
            let build = ["make", "dist", "package"].into_iter().find(|s| has(s));
            found.push(module(Platform::Desktop, "start", build));
        }
        if WEB_PACKAGES.iter().any(|package| uses(package)) {
            let run = ["dev", "start", "serve"].into_iter().find(|s| has(s));
            if let Some(run) = run {
                let build = has("build").then_some("build");
                found.push(module(Platform::Web, run, build));
            }
        }
    }
    found
}

/// 按锁文件判断项目用的包管理器，默认 `npm`。
pub(super) fn manager(dir: &Path) -> &'static str {
    let locks = [
        ("pnpm-lock.yaml", "pnpm"),
        ("yarn.lock", "yarn"),
        ("bun.lock", "bun"),
        ("bun.lockb", "bun"),
    ];
    let found = locks.into_iter().find(|(lock, _)| dir.join(lock).is_file());
    found.map_or("npm", |(_, manager)| manager)
}
