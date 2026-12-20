//! The Dock and winit's default application menu own Hide, Show and Quit.
//! A second launch from a shell (or another copy of the app) can also
//! request a restore, including while the first launch starts the Hub.
use anyhow::{ensure, Context, Result};
use objc2::sel;
use objc2_app_kit::{
    NSAlert, NSAlertStyle, NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem,
};
use objc2_foundation::{ns_string, MainThreadMarker, NSString};
use std::{
    fs::{DirBuilder, File, OpenOptions, TryLockError},
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::Path,
};

pub enum Action {
    Attention,
    Wake(String, bool, std::sync::mpsc::Sender<bool>),
}

pub fn wake_dialog(text: &str, question: bool) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    // Run on the AppKit event loop. The first (default) button never launches.
    unsafe {
        let alert = NSAlert::new(mtm);
        alert.setMessageText(ns_string!("Trellis · 派单"));
        alert.setInformativeText(&NSString::from_str(text));
        if question {
            let _: *mut objc2::runtime::AnyObject =
                objc2::msg_send![&*alert,addButtonWithTitle: ns_string!("否")];
            let _: *mut objc2::runtime::AnyObject =
                objc2::msg_send![&*alert,addButtonWithTitle: ns_string!("是，唤醒")];
        }
        alert.runModal() == 1001 && question
    }
}

pub fn choose_folder() -> Option<String> {
    let mtm = MainThreadMarker::new()?;
    // AppKit must own the modal on the UI thread. Validate the selected
    // folder again in the normal source reader before remembering it.
    unsafe {
        let picker = objc2_app_kit::NSOpenPanel::openPanel(mtm);
        picker.setCanChooseDirectories(true);
        picker.setCanChooseFiles(false);
        picker.setAllowsMultipleSelection(false);
        picker.setShowsHiddenFiles(true);
        picker.setResolvesAliases(false);
        picker.setCanCreateDirectories(false);
        picker.setPrompt(Some(ns_string!("选择目录")));
        if picker.runModal() != 1 {
            return None;
        }
        picker.URL()?.path().map(|s|s.to_string())
    }
}

pub struct Instance(File);

pub fn claim() -> Result<Option<Instance>> {
    let home = std::env::home_dir().context("无法找到 macOS 主目录")?;
    let dir = home.join("Library/Application Support/Trellis");
    DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    claim_at(&dir.join("desktop.lock"))
}

fn claim_at(path: &Path) -> Result<Option<Instance>> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.nlink() == 1,
        "桌面锁文件无效"
    );
    match file.try_lock() {
        // Keep the descriptor open. The OS releases the lock on exit/crash.
        // Never unlink: competing launches must all lock the same inode.
        Ok(()) => Ok(Some(Instance(file))),
        Err(TryLockError::WouldBlock) => {
            // Coalesce concurrent requests in one byte. No arguments, data
            // directories cross the process boundary.
            file.write_all(&[1])?;
            Ok(None)
        }
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

impl Instance {
    pub fn restore_requested(&self) -> bool {
        self.0.metadata().is_ok_and(|m| m.len() != 0) && self.0.set_len(0).is_ok()
    }
}

pub fn unhide() {
    if let Some(mtm) = MainThreadMarker::new() {
        // SAFETY: on the AppKit main thread, with a nil sender.
        unsafe { NSApplication::sharedApplication(mtm).unhide(None) }
    }
}

// Keep the application menu (including Command-Q) installed by winit.
pub fn install_menus() -> Result<()> {
    let mtm = MainThreadMarker::new().context("桌面窗口需要在主线程启动")?;
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: the menu is owned by NSApplication on this main thread.
    let bar = unsafe { app.mainMenu() }.context("未能加载 macOS 应用菜单")?;
    for (name, commands) in [
        (
            "编辑",
            &[
                ("撤销", sel!(undo:), "z", false),
                ("重做", sel!(redo:), "z", true),
                ("剪切", sel!(cut:), "x", false),
                ("复制", sel!(copy:), "c", false),
                ("粘贴", sel!(paste:), "v", false),
                ("全选", sel!(selectAll:), "a", false),
            ][..],
        ),
        (
            "窗口",
            &[
                ("最小化", sel!(performMiniaturize:), "m", false),
                ("关闭窗口", sel!(performClose:), "w", false),
            ][..],
        ),
    ] {
        let header = NSMenuItem::new(mtm);
        // SAFETY: each menu is freshly allocated on the main thread.
        let menu = unsafe { NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str(name)) };
        for &(title, action, key, shift) in commands {
            // SAFETY: these are standard one-argument AppKit actions. No
            // custom target or borrowed pointer is retained by the menu.
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    mtm.alloc(),
                    &NSString::from_str(title),
                    Some(action),
                    &NSString::from_str(key),
                )
            };
            if shift {
                item.setKeyEquivalentModifierMask(
                    NSEventModifierFlags::NSEventModifierFlagCommand
                        | NSEventModifierFlags::NSEventModifierFlagShift,
                );
            }
            menu.addItem(&item);
        }
        header.setSubmenu(Some(&menu));
        bar.addItem(&header);
    }
    Ok(())
}

pub fn error(text: &str) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: AppKit alert and owned strings are used only on the main thread.
    unsafe {
        let _app = NSApplication::sharedApplication(mtm);
        let alert = NSAlert::new(mtm);
        alert.setAlertStyle(NSAlertStyle::Critical);
        alert.setMessageText(ns_string!("Trellis 无法启动"));
        alert.setInformativeText(&NSString::from_str(text));
        alert.runModal();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extra_launch_wakes_owner_and_lock_is_reusable() {
        let path = std::env::temp_dir().join(format!("trellis-{}.lock", uuid::Uuid::new_v4()));
        let owner = claim_at(&path).unwrap().unwrap();
        assert!(!owner.restore_requested());
        assert!(claim_at(&path).unwrap().is_none());
        assert!(owner.restore_requested());
        assert!(!owner.restore_requested());
        drop(owner);
        assert!(claim_at(&path).unwrap().is_some());
        std::fs::remove_file(path).unwrap();
    }
}
