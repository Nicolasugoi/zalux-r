//! Mục Chụp & OCR (S5): cấu hình sẵn tuỳ chọn cho Pillar B (chụp màn hình)
//! và Pillar C (OCR cục bộ). Engine thật được gắn ở các slice sau (S6/S8).

use super::*;
use super::hotkeys::format_combo_display;

impl SettingsModalView {
    pub(super) fn render_capture_ocr_tab(
        &self,
        lang: Lang,
        cfg: &window_state::ShellSettings,
        pal: Palette,
        is_wide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_macos = cfg!(target_os = "macos");
        let st_send = self.store.clone();
        let st_attach = self.store.clone();
        let st_loupe = self.store.clone();
        let st_ocr = self.store.clone();
        let st_ocr_auto = self.store.clone();

        // --- Cột trái: Chụp màn hình (ShareX) ---
        let send_card = div()
            .w_full()
            .rounded(px(12.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(t(
                                lang,
                                "Hành vi mặc định khi nhấn Enter",
                                "Default action on Enter",
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(pal.muted)
                            .whitespace_normal()
                            .child(t(
                                lang,
                                "Chọn vùng chụp xong, Enter sẽ gửi ngay hoặc đính kèm vào ô soạn tin.",
                                "After selecting a region, Enter sends it or attaches it to the composer.",
                            )),
                    )
                    .child(
                        div()
                            .mt(px(7.0))
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .p(px(3.0))
                            .rounded(px(9.0))
                            .bg(pal.control_track)
                            .border_1()
                            .border_color(pal.border)
                            .child(seg_btn(
                                "set-capture-send-direct",
                                None,
                                t(lang, "Gửi ngay", "Send now"),
                                cfg.screenshot_default_send,
                                pal,
                                move |window, cx| {
                                    apply_shell_patch(
                                        &st_send,
                                        json!({ "screenshot_default_send": true }),
                                        Some(window),
                                        cx,
                                    );
                                },
                            ))
                            .child(seg_btn(
                                "set-capture-send-attach",
                                None,
                                t(lang, "Đính kèm vào chat", "Attach to chat"),
                                !cfg.screenshot_default_send,
                                pal,
                                move |window, cx| {
                                    apply_shell_patch(
                                        &st_attach,
                                        json!({ "screenshot_default_send": false }),
                                        Some(window),
                                        cx,
                                    );
                                },
                            )),
                    ),
            )
            .child(grouped_toggle_row(
                "set-capture-loupe",
                IconKind::ZoomIn,
                t(lang, "Kính lúp phóng đại pixel", "Pixel magnifier loupe"),
                t(
                    lang,
                    "Hiện ô kính lúp zoom và toạ độ pixel khi chọn vùng chụp",
                    "Show a zoom loupe and pixel coordinates while selecting",
                ),
                cfg.screenshot_show_loupe,
                false,
                true,
                pal,
                move |v, window, cx| {
                    apply_shell_patch(
                        &st_loupe,
                        json!({ "screenshot_show_loupe": v }),
                        Some(window),
                        cx,
                    );
                },
            ));

        let shot_row = |label: &'static str, combo: &str| {
            div()
                .w_full()
                .px(px(12.0))
                .py(px(8.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(12.0))
                        .text_color(pal.text2)
                        .whitespace_nowrap()
                        .truncate()
                        .child(label),
                )
                .child(
                    div()
                        .px(px(6.5))
                        .py(px(2.5))
                        .rounded(px(5.0))
                        .bg(pal.surface3)
                        .border_1()
                        .border_color(pal.border_strong)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(format_combo_display(combo, is_macos)),
                )
                .into_any_element()
        };
        let shortcuts_row = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(t(
                                lang,
                                "Phím tắt chụp màn hình",
                                "Screenshot shortcuts",
                            )),
                    )
                    .child(
                        div()
                            .id("set-capture-goto-hotkeys")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .bg(pal.surface2)
                            .border_1()
                            .border_color(pal.border)
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text2)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.surface3).text_color(pal.text))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.select_tab(SettingsTab::Hotkeys, cx);
                            }))
                            .child(icon(IconKind::Keyboard, 12.5, pal.muted))
                            .child(t(lang, "Đổi phím tắt", "Change shortcuts")),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .rounded(px(12.0))
                    .bg(pal.surface)
                    .border_1()
                    .border_color(pal.border)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(shot_row(
                        t(lang, "Chụp kèm Zalux", "Capture with Zalux"),
                        &cfg.hotkeys.screenshot_with_zalux,
                    ))
                    .child(
                        div()
                            .w_full()
                            .border_t_1()
                            .border_color(pal.line_soft)
                            .child(shot_row(
                                t(lang, "Chụp ẩn Zalux", "Capture hiding Zalux"),
                                &cfg.hotkeys.screenshot_hide_zalux,
                            )),
                    ),
            );

        let left_col = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(9.0))
            .child(section_title(t(lang, "Chụp màn hình", "Screenshot"), pal))
            .child(send_card)
            .child(shortcuts_row);

        // --- Cột phải: OCR cục bộ ---
        let ocr_card = div()
            .w_full()
            .rounded(px(12.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(grouped_toggle_row(
                "set-ocr-enabled",
                IconKind::ScanText,
                t(lang, "Bật quét chữ từ hình ảnh (OCR)", "Enable OCR text scanning"),
                t(
                    lang,
                    "Xử lý 100% tại máy, không gửi ảnh ra ngoài",
                    "Processed 100% on-device, images never leave this machine",
                ),
                cfg.ocr_enabled,
                false,
                false,
                pal,
                move |v, window, cx| {
                    apply_shell_patch(&st_ocr, json!({ "ocr_enabled": v }), Some(window), cx);
                },
            ))
            .child(grouped_toggle_row(
                "set-ocr-auto-lightbox",
                IconKind::Eye,
                t(
                    lang,
                    "Tự động phát hiện chữ trong Lightbox",
                    "Auto-detect text in Lightbox",
                ),
                t(
                    lang,
                    "Hiện biểu tượng quét chữ ở góc khi ảnh mở có chữ",
                    "Show the scan badge when an opened image contains text",
                ),
                cfg.ocr_auto_detect_lightbox,
                !cfg.ocr_enabled,
                true,
                pal,
                move |v, window, cx| {
                    apply_shell_patch(
                        &st_ocr_auto,
                        json!({ "ocr_auto_detect_lightbox": v }),
                        Some(window),
                        cx,
                    );
                },
            ));

        // --- Trạng thái engine thật (S8): capability + tiến độ tải live ---
        let capability = crate::system::ocr::capability();
        let ocr_download = self.store.read(cx).ocr_download.clone();
        let st_ocr_dl = self.store.clone();
        let st_ocr_del = self.store.clone();
        let st_ocr_retry = self.store.clone();
        let downloading = ocr_download
            .as_ref()
            .is_some_and(|p| p.failed.is_none());
        let failed_msg = ocr_download.as_ref().and_then(|p| p.failed.clone());
        let is_ready = matches!(capability, crate::system::ocr::OcrCapability::Ready { .. });

        let (dot_color, engine_title, engine_desc): (gpui::Hsla, String, String) = if downloading {
            let p = ocr_download.as_ref().expect("đang tải");
            let total = p.total_bytes.max(1) as f64;
            let pct = (p.downloaded_bytes as f64 / total * 100.0).clamp(0.0, 100.0);
            (
                pal.accent,
                t(lang, "Đang tải mô hình OCR", "Downloading OCR model").to_string(),
                format!(
                    "({}/{}) {} · {:.1} / {:.1} MB · {:.0}%",
                    p.file_index,
                    p.file_total,
                    p.file_name,
                    p.downloaded_bytes as f64 / 1_000_000.0,
                    total / 1_000_000.0,
                    pct
                ),
            )
        } else {
            match &capability {
                crate::system::ocr::OcrCapability::Ready { .. } if is_macos => (
                    pal.green,
                    t(lang, "Apple Vision · Sẵn sàng", "Apple Vision · Ready").to_string(),
                    t(
                        lang,
                        "vi-VN / en-US · 0 MB — engine hệ điều hành, nhận diện tức thì",
                        "vi-VN / en-US · 0 MB — built-in OS engine, instant recognition",
                    )
                    .to_string(),
                ),
                crate::system::ocr::OcrCapability::Ready { .. } => (
                    pal.green,
                    t(
                        lang,
                        "PP-OCRv5 Tiếng Việt · Sẵn sàng",
                        "PP-OCRv5 Vietnamese · Ready",
                    )
                    .to_string(),
                    t(
                        lang,
                        "vi-VN / en-US · Chạy 100% cục bộ trên máy",
                        "vi-VN / en-US · Runs 100% locally on this machine",
                    )
                    .to_string(),
                ),
                crate::system::ocr::OcrCapability::NeedsModelDownload { .. } => (
                    pal.amber,
                    t(
                        lang,
                        "Chưa tải mô hình OCR (~13 MB)",
                        "OCR model not downloaded (~13 MB)",
                    )
                    .to_string(),
                    t(
                        lang,
                        "Hỗ trợ đầy đủ tiếng Việt có dấu & tiếng Anh · Xác thực SHA-256 · Chạy 100% cục bộ",
                        "Full Vietnamese (with diacritics) & English support · SHA-256 verified · 100% local",
                    )
                    .to_string(),
                ),
                crate::system::ocr::OcrCapability::Unsupported(msg) => (
                    pal.danger,
                    msg.clone(),
                    t(
                        lang,
                        "OCR không khả dụng trên hệ điều hành này",
                        "OCR is not available on this platform",
                    )
                    .to_string(),
                ),
            }
        };

        let sha_badge = (!is_macos && is_ready && !downloading).then(|| {
            div()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(5.0))
                .bg(pal.accent_soft)
                .border_1()
                .border_color(pal.accent_border)
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.accent_fg)
                .whitespace_nowrap()
                .flex_shrink_0()
                .child("SHA-256")
                .into_any_element()
        });

        let progress_ratio = if downloading {
            ocr_download.as_ref().map(|p| {
                (p.downloaded_bytes as f64 / p.total_bytes.max(1) as f64).clamp(0.0, 1.0) as f32
            })
        } else {
            None
        };

        let action_row = if downloading {
            None
        } else if failed_msg.is_some() {
            Some(
                div()
                    .id("set-ocr-retry")
                    .px(px(12.0))
                    .py(px(7.0))
                    .rounded(px(9.0))
                    .bg(pal.accent)
                    .text_color(pal.accent_ink)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.accent2))
                    .active(move |s| s.opacity(0.86))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        crate::app::ocr_actions::download_ocr_models_now(st_ocr_retry.clone(), cx);
                    })
                    .child(icon(IconKind::Download, 13.5, pal.accent_ink))
                    .child(t(lang, "Thử lại", "Retry"))
                    .into_any_element(),
            )
        } else if is_ready && !is_macos {
            Some(
                div()
                    .id("set-ocr-delete")
                    .px(px(12.0))
                    .py(px(7.0))
                    .rounded(px(9.0))
                    .bg(pal.surface3)
                    .border_1()
                    .border_color(pal.border)
                    .text_color(pal.text2)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.control_track))
                    .active(move |s| s.opacity(0.86))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        crate::app::ocr_actions::delete_ocr_models_now(st_ocr_del.clone(), cx);
                    })
                    .child(icon(IconKind::Trash, 13.5, pal.text2))
                    .child(t(lang, "Xoá mô hình", "Remove model"))
                    .into_any_element(),
            )
        } else if !is_ready && !is_macos {
            Some(
                div()
                    .id("set-ocr-download")
                    .px(px(12.0))
                    .py(px(7.0))
                    .rounded(px(9.0))
                    .bg(pal.accent)
                    .text_color(pal.accent_ink)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.accent2))
                    .active(move |s| s.opacity(0.86))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        crate::app::ocr_actions::download_ocr_models_now(st_ocr_dl.clone(), cx);
                    })
                    .child(icon(IconKind::Download, 13.5, pal.accent_ink))
                    .child(t(lang, "Tải mô hình (~13 MB)", "Download model (~13 MB)"))
                    .into_any_element(),
            )
        } else {
            None
        };

        let mut engine_card = div()
            .w_full()
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(12.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_title(
                t(lang, "Trạng thái bộ nhận diện", "Engine status"),
                pal,
            ));
        let mut header_row = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .size(px(8.0))
                    .rounded_full()
                    .bg(dot_color)
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(engine_title),
            );
        if let Some(badge) = sha_badge {
            header_row = header_row.child(badge);
        }
        engine_card = engine_card
            .child(header_row)
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(pal.muted)
                    .whitespace_normal()
                    .child(engine_desc),
            );
        if let Some(ratio) = progress_ratio {
            engine_card = engine_card.child(
                div()
                    .w_full()
                    .h(px(6.0))
                    .rounded_full()
                    .bg(pal.control_track)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(ratio))
                            .rounded_full()
                            .bg(pal.accent),
                    ),
            );
        }
        if let Some(err) = failed_msg {
            engine_card = engine_card.child(
                div()
                    .text_size(px(11.5))
                    .text_color(pal.danger)
                    .whitespace_normal()
                    .child(err),
            );
        }
        if let Some(action) = action_row {
            engine_card = engine_card.child(div().flex().items_center().child(action));
        }

        let right_col = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(9.0))
            .child(section_title(
                t(lang, "Nhận diện chữ (OCR cục bộ)", "On-device OCR"),
                pal,
            ))
            .child(ocr_card)
            .child(engine_card);

        if is_wide {
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(16.0))
                .child(left_col)
                .child(right_col)
                .into_any_element()
        } else {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(left_col)
                .child(right_col)
                .into_any_element()
        }
    }
}
