use async_channel::Sender;
use gpui::{
    App, Bounds, Context, FocusHandle, IntoElement, Render, SharedString, TitlebarOptions, Window,
    WindowBounds, WindowOptions, actions, div, prelude::*, px, rgb, size,
};

use super::{Event, SharedState, macos};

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
    div()
        .id(id)
        .px_4()
        .py_2()
        .rounded_md()
        .bg(rgb(0x253c38))
        .text_color(rgb(0xe0f4e9))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(0x34574d)))
        .on_click(move |_, _, _| {
            let _ = sender.try_send(event());
        })
        .child(text)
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
            .child(label("Every link, the right browser."));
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
