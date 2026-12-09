//! `install` 的测试：判断应用是否位于「应用程序」文件夹，应用所在的卷，以及安装的目标位置。

use super::*;

#[test]
fn applications_folders_include_the_user_one_and_subfolders() {
    let home = Path::new("/Users/me");
    for inside in [
        "/Applications/AppPad.app",
        "/Applications/Utilities/AppPad.app",
        "/Users/me/Applications/AppPad.app",
    ] {
        assert!(
            inside_applications(Path::new(inside), Some(home)),
            "{inside}"
        );
    }
    for outside in [
        "/Users/me/Downloads/AppPad.app",
        "/Volumes/AppPad/AppPad.app",
        "/ApplicationsOld/AppPad.app",
        "/Users/other/Applications/AppPad.app",
    ] {
        assert!(
            !inside_applications(Path::new(outside), Some(home)),
            "{outside}"
        );
    }
}

#[test]
fn the_volume_is_the_first_folder_under_volumes() {
    assert_eq!(
        volume_of(Path::new("/Volumes/AppPad 1/AppPad.app")),
        Some(PathBuf::from("/Volumes/AppPad 1"))
    );
    assert_eq!(volume_of(Path::new("/Users/me/Downloads/AppPad.app")), None);
}

/// 装到「应用程序」文件夹的总是 `AppPad.app`：不替换旁边的官方 Winc（`winc.app`）。
#[test]
fn the_app_is_installed_as_apppad_beside_winc() {
    let folder = Path::new("/Applications");
    assert_eq!(target_in(folder), Path::new("/Applications/AppPad.app"));
    assert_ne!(target_in(folder), Path::new("/Applications/winc.app"));
}
