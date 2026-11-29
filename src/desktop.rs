mod macos;
mod status;
mod updates;

use std::{cell::RefCell, fs::File, path::PathBuf, rc::Rc, time::Duration};

use anyhow::Result;
use async_channel::Sender;
use gpui::{App, Application, KeyBinding, WindowHandle};

use self::{
    macos::{Editor, EditorCommand, EditorEffect, Event, NativeBridge},
    status::{CloseStatus, NextControl, PreviousControl, Quit, StatusView},
};
use tern::{
    APP_ID,
    config::ConfigStore,
    dispatch::may_retry_in_safari,
    routing::{Request, Target},
};

type SharedState = Rc<RefCell<State>>;

struct State {
    config: ConfigStore,
    sender: Sender<Event>,
    _lock: File,
    native: NativeBridge,
    status_window: Option<WindowHandle<StatusView>>,
    editor: Option<Editor>,
    last_error: Option<String>,
    http_handler: Option<String>,
    https_handler: Option<String>,
    registration_pending: usize,
    received_url: bool,
    update_check: Option<bool>,
    last_announced_version: Option<semver::Version>,
    update_window: Option<WindowHandle<status::UpdateView>>,
}

impl State {
    fn update_defaults(&mut self) {
        self.http_handler = macos::default_handler("http");
        self.https_handler = macos::default_handler("https");
    }

    fn is_default(&self) -> bool {
        self.http_handler.as_deref() == Some(APP_ID)
            && self.https_handler.as_deref() == Some(APP_ID)
    }

    fn setup_incomplete(&self) -> bool {
        !self.is_default() || self.config.error().is_some()
    }

    fn record_error(&mut self, message: String) {
        // No URL history or full URLs in diagnostics.
        self.last_error = Some(message);
    }

    fn open_url(&mut self, url: &str, source: Option<&str>) {
        self.received_url = true;
        self.config.refresh_if_changed();
        let request = match Request::parse(url, source) {
            Ok(request) => request,
            Err(error) => {
                self.record_error(error.to_string());
                return;
            }
        };
        let target = self.config.active().route(&request).target;
        if let Err(error) = macos::dispatch(target, url, &self.sender) {
            let fallback = may_retry_in_safari(target).then_some(url);
            let bundle_id = target.bundle_id.clone();
            self.dispatch_failure(&bundle_id, fallback, &format!("{error:#}"));
        }
    }

    fn dispatch_failure(&mut self, bundle_id: &str, safari_url: Option<&str>, error: &str) {
        let message = format!("Could not open {bundle_id}: {error}");
        if let Some(url) = safari_url {
            self.record_error(format!("{message}. Trying Safari."));
            if let Err(error) = macos::dispatch(&Target::safari(), url, &self.sender) {
                self.record_error(format!("Safari fallback failed: {error:#}"));
            }
        } else {
            self.record_error(message);
        }
    }

    fn update_menu(&self) {
        self.native
            .set_problem(self.config.error().is_some() || self.last_error.is_some());
    }

    fn check_updates(&mut self, manual: bool) -> std::io::Result<()> {
        if let Some(pending_manual) = &mut self.update_check {
            *pending_manual |= manual;
            return Ok(());
        }
        let sender = self.sender.clone();
        std::thread::Builder::new()
            .name("tern-update-check".into())
            .spawn(move || {
                let result = updates::check().map_err(|error| error.to_string());
                let _ = sender.try_send(Event::UpdateChecked(result));
            })?;
        self.update_check = Some(manual);
        Ok(())
    }
}

pub fn run(path: PathBuf, show_status: bool) -> Result<()> {
    let lock = macos::instance_lock()?;
    let (sender, receiver) = async_channel::unbounded();
    let application = Application::new();
    // Constructing GPUI installs its platform hooks. Replace only its URL-event
    // handler, preserving its delegate and its single native application loop.
    let native = NativeBridge::install(sender.clone())?;
    // GPUI can receive platform URL callbacks during initialization. Preserve
    // those requests even if a native sender descriptor is no longer available.
    let url_sender = sender.clone();
    application.on_open_urls(move |urls| {
        for url in urls {
            let _ = url_sender.try_send(Event::Open { url, source: None });
        }
    });
    let reopen_sender = sender.clone();
    application.on_reopen(move |_| {
        let _ = reopen_sender.try_send(Event::Status);
    });
    let state = Rc::new(RefCell::new(State {
        config: ConfigStore::new(path),
        sender,
        _lock: lock,
        native,
        status_window: None,
        editor: None,
        last_error: None,
        http_handler: None,
        https_handler: None,
        registration_pending: 0,
        received_url: false,
        update_check: None,
        last_announced_version: None,
        update_window: None,
    }));
    application.run(move |cx| {
        let native_ready = {
            let mut state = state.borrow_mut();
            match state.native.finish_launch() {
                Ok(()) => true,
                Err(error) => {
                    state.record_error(format!("Cannot initialize the menu bar: {error:#}"));
                    false
                }
            }
        };
        cx.bind_keys([
            KeyBinding::new("cmd-w", CloseStatus, Some("Status")),
            KeyBinding::new("cmd-q", Quit, Some("Status")),
            KeyBinding::new("tab", NextControl, Some("Status")),
            KeyBinding::new("shift-tab", PreviousControl, Some("Status")),
        ]);
        state.borrow_mut().update_defaults();
        state.borrow().update_menu();
        if show_status || !native_ready {
            status::open(&state, cx);
        }
        let update_sender = state.borrow().sender.clone();
        let timer = cx.background_executor().clone();
        cx.spawn(async move |_| {
            while update_sender
                .try_send(Event::CheckUpdates { manual: false })
                .is_ok()
            {
                timer.timer(Duration::from_secs(24 * 60 * 60)).await;
            }
        })
        .detach();
        // No idle polling: native events and completion callbacks wake this task.
        cx.spawn(async move |cx| {
            while let Ok(event) = receiver.recv().await {
                if cx.update(|cx| process_event(event, &state, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    });
    Ok(())
}

fn process_event(event: Event, state: &SharedState, cx: &mut App) {
    let mut show = false;
    let mut update = None;
    {
        let mut state = state.borrow_mut();
        match event {
            Event::Open { url, source } => state.open_url(&url, source.as_deref()),
            Event::ManualLaunch => show = !state.received_url && state.setup_incomplete(),
            Event::Status => {
                state.config.refresh_if_changed();
                state.update_defaults();
                show = true;
            }
            Event::EditConfig => {
                let State {
                    config,
                    editor,
                    sender,
                    ..
                } = &mut *state;
                editor
                    .get_or_insert_with(|| Editor::new(config.path().to_owned(), sender.clone()))
                    .show();
            }
            Event::Configuration(command) => {
                state.edit_configuration(command, cx);
                return;
            }
            Event::OpenToml => state.open_toml(),
            Event::Reload => {
                state.config.reload();
                state.update_defaults();
            }
            Event::CheckUpdates { manual } => {
                if state.check_updates(manual).is_err() && manual {
                    update = Some(status::UpdateNotice::Failed(
                        "Could not start the update check.".into(),
                    ));
                }
            }
            Event::UpdateChecked(result) => {
                let manual = state.update_check.take().unwrap_or(false);
                match result {
                    Ok(Some(release))
                        if manual
                            || state.last_announced_version.as_ref() != Some(&release.version) =>
                    {
                        state.last_announced_version = Some(release.version.clone());
                        update = Some(status::UpdateNotice::Available(release));
                    }
                    Ok(None) if manual => update = Some(status::UpdateNotice::Current),
                    Err(error) if manual => update = Some(status::UpdateNotice::Failed(error)),
                    _ => {}
                }
            }
            Event::ClearError => state.last_error = None,
            Event::RegisterDefault if state.registration_pending == 0 => {
                match macos::register_default(state.sender.clone()) {
                    Ok(()) => {
                        state.registration_pending = 2;
                        state.last_error = None;
                    }
                    Err(error) => {
                        state.record_error(format!("{error:#}"));
                        show = true;
                    }
                }
            }
            Event::RegisterDefault => {}
            Event::RegistrationFinished { scheme, result } => {
                state.registration_pending = state.registration_pending.saturating_sub(1);
                if let Err(error) = result {
                    state.record_error(format!("Could not register {scheme}: {error}"));
                }
                state.update_defaults();
            }
            Event::DispatchFailed {
                bundle_id,
                safari_url,
                error,
            } => {
                state.dispatch_failure(&bundle_id, safari_url.as_deref(), &error);
            }
            Event::Error(error) => state.record_error(error),
            Event::Quit if state.editor.is_some() => {
                state.edit_configuration(EditorCommand::Quit, cx);
            }
            Event::Quit => cx.quit(),
        }
        state.update_menu();
    }
    if show {
        status::open(state, cx);
    }
    if let Some(notice) = update {
        status::open_update(state, cx, notice);
    }
    cx.refresh_windows();
}

impl State {
    fn open_toml(&mut self) {
        if let Err(error) = macos::open_config(self.config.path()) {
            self.record_error(format!("Cannot open TOML: {error:#}"));
        }
        self.config.reload();
    }

    fn edit_configuration(&mut self, command: EditorCommand, cx: &mut App) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        match editor.handle(command, &mut self.config) {
            EditorEffect::None => {}
            EditorEffect::RefreshStatus => {
                self.update_menu();
                cx.refresh_windows();
            }
            EditorEffect::Close => {
                if let Some(editor) = self.editor.take() {
                    editor.close();
                }
            }
            EditorEffect::OpenToml => {
                if let Err(error) = macos::open_config(self.config.path()) {
                    editor.show_error(&format!("Cannot open TOML: {error:#}"));
                } else {
                    self.config.reload();
                    self.update_menu();
                    cx.refresh_windows();
                }
            }
            EditorEffect::Quit => cx.quit(),
        }
    }
}
