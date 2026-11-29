use async_channel::Sender;
use gpui::{
    App, Bounds, Context, Div, FocusHandle, FontWeight, Hsla, IntoElement, Render, SharedString,
    TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds, WindowOptions, actions, div,
    linear_color_stop, linear_gradient, prelude::*, px, rgb, rgba, size,
};

use super::{
    Event, SharedState, macos,
    updates::{CURRENT_VERSION, Release},
};

actions!(tern, [CloseStatus, Quit, NextControl, PreviousControl]);

const BACKGROUND: u32 = 0x152521;
const TEXT: u32 = 0xe9efec;
const MUTED: u32 = 0xb6c6bf;
const BORDER: u32 = 0x3b5d53;
const ACCENT: u32 = 0x8cd4b1;
const WARNING: u32 = 0xf2bb8c;

fn panel() -> Div {
    div()
        .rounded(px(16.))
        .border_1()
        .border_color(rgba(0xafe3d04d))
        .bg(rgba(0x25413866))
        .p_4()
}

fn glass_options() -> (WindowBackgroundAppearance, f32) {
    if macos::reduce_transparency() {
        (WindowBackgroundAppearance::Opaque, 1.)
    } else {
        (WindowBackgroundAppearance::Blurred, 0.91)
    }
}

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
    let (window_background, backdrop_opacity) = glass_options();
    let result = cx.open_window(
        WindowOptions {
            window_background,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(560.), px(680.)),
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
                    backdrop_opacity,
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
    backdrop_opacity: f32,
}

fn detail(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(rgb(MUTED))
        .child(text.into())
}

fn section(title: &'static str) -> Div {
    panel().flex().flex_col().gap_2().child(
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
    action_button(id, text, false, move |_, _| {
        let _ = sender.try_send(event());
    })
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
                    .border_color(rgba(0xb8e1cf29))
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
                        detail("Not installed").text_color(rgb(WARNING))
                    })
            })
            .collect();
        let header = div()
            .flex()
            .items_baseline()
            .justify_between()
            .child(
                div()
                    .text_size(px(28.))
                    .line_height(px(32.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Status"),
            )
            .child(detail(format!("Version {CURRENT_VERSION}")));
        let registration = panel()
            .bg(linear_gradient(
                135.,
                linear_color_stop(rgba(0x43685c99), 0.),
                linear_color_stop(rgba(0x21403888), 1.),
            ))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(8.)).rounded_full().bg(rgb(if pending {
                        MUTED
                    } else if is_default {
                        ACCENT
                    } else {
                        WARNING
                    })))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(routing_status),
                    ),
            )
            .child(
                div().flex().flex_wrap().gap_x_4().gap_y_1().children(
                    [
                        ("HTTP", &state.http_handler),
                        ("HTTPS", &state.https_handler),
                    ]
                    .map(|(scheme, handler)| {
                        div()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .child(detail(scheme).font_weight(FontWeight::MEDIUM))
                            .child(detail(handler.clone().unwrap_or_else(|| "Unknown".into())))
                    }),
                ),
            )
            .children((!is_default && !pending).then(|| {
                let sender = sender.clone();
                div().flex().child(action_button(
                    "set-default",
                    "Set as Default Browser",
                    true,
                    move |_, _| {
                        let _ = sender.try_send(Event::RegisterDefault);
                    },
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
            .children(config_error.map(|error| detail(error).text_color(rgb(WARNING))))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(button(
                        "open-config",
                        "Edit Configuration…",
                        sender.clone(),
                        || Event::EditConfig,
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
                .text_color(rgb(WARNING))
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
            .on_action(|_: &NextControl, window, _| window.focus_next())
            .on_action(|_: &PreviousControl, window, _| window.focus_prev())
            .on_action({
                let sender = state.sender.clone();
                move |_: &Quit, _, _| {
                    let _ = sender.try_send(Event::Quit);
                }
            })
            .size_full()
            .overflow_y_scroll()
            .bg(Hsla::from(rgb(BACKGROUND)).opacity(self.backdrop_opacity))
            .text_color(rgb(TEXT))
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
    let bounds = Bounds::centered(None, size(px(440.), px(240.)), cx);
    let sender = state.borrow().sender.clone();
    let (window_background, backdrop_opacity) = glass_options();
    let result = cx.open_window(
        WindowOptions {
            window_background,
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
                UpdateView {
                    notice,
                    focus,
                    sender: sender.clone(),
                    backdrop_opacity,
                }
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
    sender: Sender<Event>,
    backdrop_opacity: f32,
}

impl Render for UpdateView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (title, message, available) = match &self.notice {
            UpdateNotice::Available(release) => (
                "An update is available",
                Some("Download the new version from the GitHub release."),
                Some(release),
            ),
            UpdateNotice::Current => ("Tern is up to date", None, None),
            UpdateNotice::Failed(message) => {
                ("Could not check for updates", Some(message.as_str()), None)
            }
        };
        let close_label = if available.is_some() {
            "Later"
        } else {
            "Close"
        };
        div()
            .id("update-notice")
            .key_context("Status")
            .track_focus(&self.focus)
            .on_action(|_: &CloseStatus, window, _| window.remove_window())
            .on_action(|_: &NextControl, window, _| window.focus_next())
            .on_action(|_: &PreviousControl, window, _| window.focus_prev())
            .on_action({
                let sender = self.sender.clone();
                move |_: &Quit, _, _| {
                    let _ = sender.try_send(Event::Quit);
                }
            })
            .size_full()
            .overflow_y_scroll()
            .bg(Hsla::from(rgb(BACKGROUND)).opacity(self.backdrop_opacity))
            .text_color(rgb(TEXT))
            .text_size(px(14.))
            .line_height(px(20.))
            .p_6()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(20.))
                            .line_height(px(24.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .children(message.map(|message| detail(message.to_owned())))
                    .child(
                        panel()
                            .flex()
                            .gap_6()
                            .child(version("Installed", CURRENT_VERSION.to_owned()))
                            .children(available.map(|release| {
                                version("Available", release.version.to_string())
                                    .text_color(rgb(ACCENT))
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .justify_end()
                            .child(action_button(
                                "close-update",
                                close_label,
                                available.is_none(),
                                |window, _| {
                                    window.remove_window();
                                },
                            ))
                            .children(available.map(|release| {
                                let url = release.url();
                                action_button(
                                    "view-release",
                                    "View Release",
                                    true,
                                    move |window, cx| {
                                        cx.open_url(&url);
                                        window.remove_window();
                                    },
                                )
                            })),
                    ),
            )
    }
}

fn version(label: &'static str, value: String) -> Div {
    div()
        .flex()
        .flex_col()
        .child(detail(label))
        .child(div().font_weight(FontWeight::MEDIUM).child(value))
}

fn action_button(
    id: &'static str,
    title: &'static str,
    primary: bool,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (fill, hover, pressed, ink) = if primary {
        (ACCENT, 0xa4e3c4, 0x70bb97, BACKGROUND)
    } else {
        (0x202a26, 0x2c3a34, 0x18211d, TEXT)
    };
    div()
        .id(id)
        .tab_index(0)
        .px_3()
        .py_1()
        .min_h(px(32.))
        .flex()
        .items_center()
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(if primary { ACCENT } else { BORDER }))
        .bg(rgb(fill))
        .text_size(px(13.))
        .text_color(rgb(ink))
        .cursor_pointer()
        .hover(move |style| style.bg(rgb(hover)))
        .active(move |style| style.bg(rgb(pressed)))
        .focus(|style| style.border_color(rgb(TEXT)))
        .on_click(move |_, window, cx| action(window, cx))
        .child(title)
}
