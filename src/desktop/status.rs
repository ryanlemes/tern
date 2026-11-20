use async_channel::Sender;
use gpui::{
    App, Bounds, Context, FocusHandle, IntoElement, Render, SharedString, TitlebarOptions, Window,
    WindowBounds, WindowOptions, actions, div, prelude::*, px, rgb, size,
};

use super::{
    Event, SharedState, macos,
    updates::{CURRENT_VERSION, Release},
};

actions!(tern, [CloseStatus, Quit]);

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
                size(px(600.), px(680.)),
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

fn label(text: impl Into<SharedString>) -> impl IntoElement {
    let text: SharedString = text.into();
    div()
        .text_size(px(12.))
        .text_color(rgb(0x889493))
        .child(text)
}

fn button(
    id: &'static str,
    text: &'static str,
    sender: Sender<Event>,
    event: fn() -> Event,
) -> impl IntoElement {
    action_button(id, text, move |_, _| {
        let _ = sender.try_send(event());
    })
}

impl Render for StatusView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.borrow();
        let default_text = if state.is_default() {
            "Ready to route your links"
        } else {
            "Set Tern as your default browser"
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
                let mut detail = target.bundle_id.clone();
                if let Some(profile) = &target.profile {
                    detail.push_str(&format!(" · {profile}"));
                }
                if target.incognito {
                    detail.push_str(" · Incognito");
                }
                let installed = macos::installed(&target.bundle_id);
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py_3()
                    .border_b_1()
                    .border_color(rgb(0x293230))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(name.clone())
                            .child(label(if installed {
                                "Installed"
                            } else {
                                "Not installed"
                            })),
                    )
                    .child(label(detail))
            })
            .collect();
        let handlers = format!(
            "HTTP: {}  ·  HTTPS: {}",
            state.http_handler.as_deref().unwrap_or("Unknown"),
            state.https_handler.as_deref().unwrap_or("Unknown")
        );
        let header = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_size(px(34.)).child("Tern"))
            .child(label(format!("Version {CURRENT_VERSION}")));
        let registration = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_size(px(19.)).child(default_text))
            .child(label(handlers))
            .child(button(
                "set-default",
                if state.registration_pending > 0 {
                    "Waiting for macOS…"
                } else {
                    "Set as Default Browser"
                },
                sender.clone(),
                || Event::RegisterDefault,
            ));
        let configuration = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_size(px(19.)).child("Configuration"))
            .child(config_text)
            .child(label(state.config.path().display().to_string()))
            .child(label(format!(
                "{} rules · Fallback: {}",
                state.config.active().rule_count(),
                state.config.active().fallback()
            )))
            .children(config_error.map(|error| div().text_color(rgb(0xf2bb8c)).child(error)))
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
        let browsers = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_size(px(19.)).child("Browser targets"))
            .children(targets);
        let error = last_error.map(|error| {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .rounded_md()
                .bg(rgb(0x382923))
                .text_color(rgb(0xf2bb8c))
                .child(format!("Latest error\n{error}"))
                .child(button("dismiss-error", "Dismiss", sender, || {
                    Event::ClearError
                }))
        });
        div().id("status")
            .key_context("Status")
            .track_focus(&self.focus_handle)
            .on_action(|_: &CloseStatus, window, _| window.remove_window())
            .on_action(|_: &Quit, _, cx| cx.quit())
            .size_full().overflow_y_scroll()
            .bg(rgb(0x141b19)).text_color(rgb(0xe9efec)).text_size(px(14.)).p_8()
            .child(div().flex().flex_col().gap_6()
                .child(header).child(registration).child(configuration).child(browsers)
                .children(error)
                .child(label("Edit rules in TOML. Closing this window keeps Tern running in the menu bar.")))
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
