//! Điều phối chụp màn hình (Slice S6): yêu cầu chụp, hoàn tất gửi/đính kèm,
//! sao chép, lưu PNG và đóng phiên. Mọi I/O nặng chạy trên `spawn_bg` /
//! `spawn_blocking`, không chặn luồng UI GPUI.

use gpui::{App, AsyncApp, Entity};

use crate::app::{AppEvent, AppStore, chat_actions, spawn_bg};
use crate::i18n::t;
use crate::system::screenshot;

/// Yêu cầu bắt đầu chụp màn hình; no-op khi chưa đăng nhập, đang khoá app,
/// đang chụp hoặc đã có phiên chờ xử lý.
pub fn request_screenshot(store: Entity<AppStore>, exclude_zalux: bool, cx: &mut App) {
    {
        let s = store.read(cx);
        if !s.logged_in
            || s.app_lock.locked()
            || s.screenshot_capturing
            || s.screenshot_session.is_some()
        {
            return;
        }
    }
    store.update(cx, |_, cx| {
        cx.emit(AppEvent::StartScreenshotCapture { exclude_zalux });
    });
}

/// Ghi PNG ảnh chụp ra đĩa rồi gửi ngay (`send_immediately` + có hội thoại mở,
/// không bị khoá gửi nhóm) hoặc đính kèm vào khung soạn tin hiện tại.
pub fn complete_screenshot_send_or_attach(
    store: Entity<AppStore>,
    rgba: image::RgbaImage,
    send_immediately: bool,
    cx: &mut App,
) {
    let store_bg = store.clone();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let write_result = spawn_bg(async move {
            tokio::task::spawn_blocking(move || screenshot::write_rgba_to_temp_png(&rgba)).await
        })
        .await;
        let path = match write_result {
            Ok(Ok(Ok(path))) => path,
            Ok(Ok(Err(err))) => {
                store_bg.update(cx, |s, cx| {
                    let lang = s.lang();
                    s.show_toast(
                        if lang.is_en() {
                            format!("Could not save screenshot: {err}")
                        } else {
                            format!("Không lưu được ảnh chụp màn hình: {err}")
                        },
                        true,
                        cx,
                    );
                });
                return;
            }
            Ok(Err(join_err)) => {
                store_bg.update(cx, |s, cx| {
                    let lang = s.lang();
                    s.show_toast(
                        if lang.is_en() {
                            format!("Could not save screenshot: {join_err}")
                        } else {
                            format!("Không lưu được ảnh chụp màn hình: {join_err}")
                        },
                        true,
                        cx,
                    );
                });
                return;
            }
            Err(_) => {
                store_bg.update(cx, |s, cx| {
                    let lang = s.lang();
                    s.show_toast(
                        t(
                            lang,
                            "Tác vụ lưu ảnh chụp bị huỷ.",
                            "Screenshot save task was cancelled.",
                        ),
                        true,
                        cx,
                    );
                });
                return;
            }
        };
        let path_str = path.to_string_lossy().into_owned();
        cx.update(|cx| {
            let should_send_now = send_immediately
                && store_bg
                    .read(cx)
                    .active
                    .as_deref()
                    .is_some_and(|tid| !tid.trim().is_empty())
                && !store_bg.read(cx).is_active_group_send_locked();
            if should_send_now {
                chat_actions::send_files_now(store_bg.clone(), vec![path_str], cx);
            } else {
                chat_actions::queue_pending_files(store_bg.clone(), vec![path_str], cx);
                store_bg.update(cx, |_, cx| {
                    cx.emit(AppEvent::FocusComposer);
                });
            }
        });
    })
    .detach();
}

/// Sao chép ảnh chụp vào clipboard hệ thống trên nền, báo toast kết quả.
pub fn copy_screenshot_to_clipboard(
    store: Entity<AppStore>,
    rgba: image::RgbaImage,
    cx: &mut App,
) {
    let store_bg = store.clone();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = spawn_bg(async move {
            tokio::task::spawn_blocking(move || screenshot::copy_rgba_to_clipboard(&rgba)).await
        })
        .await;
        let (msg, is_error) = match result {
            Ok(Ok(Ok(()))) => (
                (
                    "Đã sao chép ảnh chụp vào bộ nhớ tạm",
                    "Screenshot copied to clipboard",
                ),
                false,
            ),
            Ok(Ok(Err(err))) => {
                store_bg.update(cx, |s, cx| {
                    let lang = s.lang();
                    s.show_toast(
                        if lang.is_en() {
                            format!("Could not copy screenshot: {err}")
                        } else {
                            format!("Không sao chép được ảnh chụp: {err}")
                        },
                        true,
                        cx,
                    );
                });
                return;
            }
            Ok(Err(join_err)) => {
                store_bg.update(cx, |s, cx| {
                    let lang = s.lang();
                    s.show_toast(
                        if lang.is_en() {
                            format!("Could not copy screenshot: {join_err}")
                        } else {
                            format!("Không sao chép được ảnh chụp: {join_err}")
                        },
                        true,
                        cx,
                    );
                });
                return;
            }
            Err(_) => {
                store_bg.update(cx, |s, cx| {
                    let lang = s.lang();
                    s.show_toast(
                        t(
                            lang,
                            "Tác vụ sao chép ảnh chụp bị huỷ.",
                            "Screenshot copy task was cancelled.",
                        ),
                        true,
                        cx,
                    );
                });
                return;
            }
        };
        let _ = msg;
        store_bg.update(cx, |s, cx| {
            let lang = s.lang();
            s.show_toast(t(lang, msg.0, msg.1), is_error, cx);
        });
    })
    .detach();
}

/// Mở hộp thoại Lưu PNG rồi ghi file tại đường dẫn người dùng chọn.
pub fn save_screenshot_png(store: Entity<AppStore>, rgba: image::RgbaImage, cx: &mut App) {
    let store_bg = store.clone();
    let ts = crate::system::unix_ms();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let dialog = rfd::AsyncFileDialog::new()
            .add_filter("PNG", &["png"])
            .set_file_name(format!("zalux-screenshot-{ts}.png"));
        let Some(file) = dialog.save_file().await else {
            return;
        };
        let path = file.path().to_path_buf();
        let result = spawn_bg(async move {
            tokio::task::spawn_blocking(move || {
                let bytes = screenshot::encode_rgba_png(&rgba)?;
                std::fs::write(&path, bytes).map_err(|e| format!("ghi PNG: {e}"))?;
                Ok::<(), String>(())
            })
            .await
        })
        .await;
        store_bg.update(cx, |s, cx| {
            let lang = s.lang();
            match result {
                Ok(Ok(Ok(()))) => {
                    s.show_toast(
                        t(lang, "Đã lưu ảnh chụp màn hình", "Screenshot saved"),
                        false,
                        cx,
                    );
                }
                Ok(Ok(Err(err))) => {
                    s.show_toast(
                        if lang.is_en() {
                            format!("Could not save screenshot: {err}")
                        } else {
                            format!("Không lưu được ảnh chụp màn hình: {err}")
                        },
                        true,
                        cx,
                    );
                }
                Ok(Err(join_err)) => {
                    s.show_toast(
                        if lang.is_en() {
                            format!("Could not save screenshot: {join_err}")
                        } else {
                            format!("Không lưu được ảnh chụp màn hình: {join_err}")
                        },
                        true,
                        cx,
                    );
                }
                Err(_) => {
                    s.show_toast(
                        t(
                            lang,
                            "Tác vụ lưu ảnh chụp bị huỷ.",
                            "Screenshot save task was cancelled.",
                        ),
                        true,
                        cx,
                    );
                }
            }
        });
    })
    .detach();
}

/// Đóng phiên chụp; LUÔN khôi phục cửa sổ chính nếu phiên chụp ở chế độ ẩn Zalux.
pub fn close_screenshot_session(store: Entity<AppStore>, cx: &mut App) {
    let exclude_zalux = store.update(cx, |s, cx| {
        let exclude_zalux = s
            .screenshot_session
            .take()
            .is_some_and(|sess| sess.exclude_zalux);
        s.screenshot_capturing = false;
        cx.notify();
        exclude_zalux
    });
    if exclude_zalux {
        store.update(cx, |_, cx| {
            cx.emit(AppEvent::FocusMainWindow);
        });
    }
}
