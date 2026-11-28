use async_channel::Sender;
use gpui::{
    App, Bounds, Context, Div, FocusHandle, FontWeight, IntoElement, Render, SharedString,
    TitlebarOptions, Window, WindowBounds, WindowOptions, actions, div, prelude::*, px, rgb, size,
};

use super::{
    Event, SharedState, macos,
    updates::{CURRENT_VERSION, Release},
};

actions!(tern, [CloseStatus, Quit]);

const STATUS_TEXT: u32 = 0xe9efec;
const STATUS_MUTED: u32 = 0xa1afaa;
const STATUS_BORDER: u32 = 0x303b37;
const STATUS_READY: u32 = 0x8cd4b1;
const STATUS_WARNING: u32 = 0xf2bb8c;

pub(super) fn open(state: &SharedState, cx: &mut App) {
    let existing = state.borrow().status_window;
    if let Some(window) = existing
        && window
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        cx.activate(true);
        return;
    }
    let view_state = state.clone();
    let result = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(560.), px(660.)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("Tern".into()),
                ..Default::default()
            }),
            window_min_size: Some(size(px(500.), px(500.))),
            ..Default::default()
        },
        move |window, cx| {
            cx.new(|cx| {
                let focus_handle = cx.focus_handle();
                window.focus(&focus_handle);
                StatusView {
                    state: view_state,
                    focus_handle,
                }
            })
        },
    );
    match result {
        Ok(window) => {
            state.borrow_mut().status_window = Some(window);
            cx.activate(true);
        }
        Err(error) => {
            let mut state = state.borrow_mut();
            state.record_error(format!("Cannot open status window: {error}"));
            state.native.set_problem(true);
        }
    }
}

pub(super) struct StatusView {
    state: SharedState,
    focus_handle: FocusHandle,
}

fn detail(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(rgb(STATUS_MUTED))
        .child(text.into())
}

fn section(title: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .border_t_1()
        .border_color(rgb(STATUS_BORDER))
        .pt_4()
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(16.))
                .child(title),
        )
}

fn button(
    id: &'static str,
    text: &'static str,
    sender: Sender<Event>,
    event: fn() -> Event,
) -> impl IntoElement {
    div()
        .id(id)
        .px_3()
        .py_1()
        .min_h(px(32.))
        .flex()
        .items_center()
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(STATUS_BORDER))
        .bg(rgb(0x202a26))
        .text_size(px(13.))
        .text_color(rgb(STATUS_TEXT))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(0x2c3a34)))
        .active(|style| style.bg(rgb(0x18211d)))
        .on_click(move |_, _, _| {
            let _ = sender.try_send(event());
        })
        .child(text)
}

impl Render for StatusView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.borrow();
        let is_default = state.is_default();
        let pending = state.registration_pending > 0;
        let routing_status = if pending {
            "Waiting for macOS…"
        } else if is_default {
            "Tern is the default browser"
        } else {
            "Default browser setup needed"
        };
        let config_text = match (state.config.loaded(), state.config.error()) {
            (_, None) => "Configuration is valid",
            (true, Some(_)) => "Using the last valid configuration",
            (false, Some(_)) => "Using Safari until configuration is ready",
        };
        let config_error = state.config.error().map(str::to_owned);
        let last_error = state.last_error.clone();
        let sender = state.sender.clone();
        let targets: Vec<_> = state
            .config
            .active()
            .targets()
            .iter()
            .map(|(name, target)| {
                let mut target_detail = target.bundle_id.clone();
                if let Some(profile) = &target.profile {
                    target_detail.push_str(&format!(" · {profile}"));
                }
                if target.incognito {
                    target_detail.push_str(" · Incognito");
                }
                let installed = macos::installed(&target.bundle_id);
                div()
                    .flex()
                    .items_start()
                    .gap_4()
                    .py_2()
                    .border_t_1()
                    .border_color(rgb(STATUS_BORDER))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
                            .child(div().font_weight(FontWeight::MEDIUM).child(name.clone()))
                            .child(detail(target_detail)),
                    )
                    .child(if installed {
                        detail("Installed")
                    } else {
                        detail("Not installed").text_color(rgb(STATUS_WARNING))
                    })
            })
            .collect();
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(24.))
                    .line_height(px(28.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Status"),
            )
            .child(detail(format!("Version {CURRENT_VERSION}")));
        let registration = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(STATUS_BORDER))
            .bg(rgb(0x1c2622))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(8.)).rounded_full().bg(rgb(if pending {
                        STATUS_MUTED
                    } else if is_default {
                        STATUS_READY
                    } else {
                        STATUS_WARNING
                    })))
                    .child(div().font_weight(FontWeight::MEDIUM).child(routing_status)),
            )
            .child(
                div().flex().flex_wrap().gap_x_4().gap_y_1().children(
                    [
                        ("HTTP", &state.http_handler),
                        ("HTTPS", &state.https_handler),
                    ]
                    .map(|(scheme, handler)| {
                        detail(format!(
                            "{scheme}  {}",
                            handler.as_deref().unwrap_or("Unknown")
                        ))
                    }),
                ),
            )
            .children((!is_default && !pending).then(|| {
                div().flex().child(button(
                    "set-default",
                    "Set as Default Browser",
                    sender.clone(),
                    || Event::RegisterDefault,
                ))
            }));
        let rule_count = state.config.active().rule_count();
        let rule_label = if rule_count == 1 { "rule" } else { "rules" };
        let configuration = section("Configuration")
            .child(div().child(config_text))
            .child(detail(state.config.path().display().to_string()))
            .child(detail(format!(
                "{rule_count} {rule_label} · Fallback: {}",
                state.config.active().fallback()
            )))
            .children(config_error.map(|error| detail(error).text_color(rgb(STATUS_WARNING))))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(button(
                        "open-config",
                        "Open Configuration",
                        sender.clone(),
                        || Event::OpenConfig,
                    ))
                    .child(button("reload-config", "Reload", sender.clone(), || {
                        Event::Reload
                    })),
            );
        let browsers = section("Browser targets").child(div().children(targets));
        let error = last_error.map(|error| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(12.))
                .bg(rgb(0x382923))
                .text_color(rgb(STATUS_WARNING))
                .child(div().font_weight(FontWeight::MEDIUM).child("Latest error"))
                .child(div().child(error))
                .child(
                    div()
                        .flex()
                        .child(button("dismiss-error", "Dismiss", sender, || {
                            Event::ClearError
                        })),
                )
        });
        div()
            .id("status")
            .key_context("Status")
            .track_focus(&self.focus_handle)
            .on_action(|_: &CloseStatus, window, _| window.remove_window())
            .on_action(|_: &Quit, _, cx| cx.quit())
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(0x141b19))
            .text_color(rgb(STATUS_TEXT))
            .text_size(px(14.))
            .line_height(px(20.))
            .p_6()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(header)
                    .child(registration)
                    .child(configuration)
                    .child(browsers)
                    .children(error)
                    .child(detail(
                        "Tern stays in the menu bar when you close this window.",
                    )),
            )
    }
}

pub(super) enum UpdateNotice {
    Available(Release),
    Current,
    Failed(String),
}

pub(super) fn open_update(state: &SharedState, cx: &mut App, notice: UpdateNotice) {
    let existing = state.borrow_mut().update_window.take();
    if let Some(window) = existing {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    let bounds = Bounds::centered(None, size(px(440.), px(225.)), cx);
    let result = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Tern Updates".into()),
                ..Default::default()
            }),
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        },
        move |window, cx| {
            cx.new(|cx| {
                let focus = cx.focus_handle();
                window.focus(&focus);
                UpdateView { notice, focus }
            })
        },
    );
    match result {
        Ok(window) => {
            state.borrow_mut().update_window = Some(window);
            cx.activate(true);
        }
        Err(error) => {
            let mut state = state.borrow_mut();
            state.record_error(format!("Could not open the update window: {error}"));
            state.update_menu();
        }
    }
}

pub(super) struct UpdateView {
    notice: UpdateNotice,
    focus: FocusHandle,
}

impl Render for UpdateView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (title, message, release_url) = match &self.notice {
            UpdateNotice::Available(release) => (
                format!("Tern {} is available", release.version),
                format!(
                    "You have version {CURRENT_VERSION}. View the release on GitHub to download the update."
                ),
                Some(release.url()),
            ),
            UpdateNotice::Current => (
                "Tern is up to date".into(),
                format!("You have version {CURRENT_VERSION}."),
                None,
            ),
            UpdateNotice::Failed(message) => {
                ("Could not check for updates".into(), message.clone(), None)
            }
        };
        let close_label = if release_url.is_some() {
            "Later"
        } else {
            "Close"
        };
        div()
            .id("update-notice")
            .key_context("Status")
            .track_focus(&self.focus)
            .on_action(|_: &CloseStatus, window, _| window.remove_window())
            .on_action(|_: &Quit, _, cx| cx.quit())
            .size_full()
            .flex()
            .flex_col()
            .gap_4()
            .p_6()
            .bg(rgb(0x141b19))
            .text_color(rgb(0xe9efec))
            .text_size(px(14.))
            .child(div().text_size(px(22.)).child(title))
            .child(div().child(message))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .children(release_url.map(|url| {
                        action_button("view-release", "View Release", move |window, cx| {
                            cx.open_url(&url);
                            window.remove_window();
                        })
                    }))
                    .child(action_button("close-update", close_label, |window, _| {
                        window.remove_window()
                    })),
            )
    }
}

fn action_button(
    id: &'static str,
    title: &'static str,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px_4()
        .py_2()
        .rounded_md()
        .bg(rgb(0x253c38))
        .text_color(rgb(0xe0f4e9))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(0x34574d)))
        .on_click(move |_, window, cx| action(window, cx))
        .child(title)
}
